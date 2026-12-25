use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use telcore_core::{AllocationKind, DeviceRole, IpamPurpose};
use telcore_core::{MasterKey, SecretKind, SecretString};
use telcore_db::oss::network::*;
use telcore_db::platform::secrets::EncryptedSecretStore;
use telcore_db::test_fixtures::{
    seed_active_subscription, seed_branch, seed_customer, seed_package, seed_service_location,
};
use telcore_db::DbError;
use uuid::Uuid;

async fn seed_branch_and_two_subscriptions(pool: &PgPool) -> (Uuid, Uuid, Uuid) {
    let suffix = &Uuid::new_v4().to_string()[..6];
    let branch_id = seed_branch(pool, &format!("BR-{suffix}"), "Cabang Jakarta").await;
    let pkg_id = seed_package(
        pool,
        &format!("PKG-{suffix}"),
        "Fiber 100Mbps",
        "350000.0000",
    )
    .await;

    let mut subs = Vec::new();
    for idx in 1..=2 {
        let cust_id = seed_customer(
            pool,
            &format!("CUST-{suffix}-{idx}"),
            &format!("Customer {idx}"),
        )
        .await;
        let loc_id = seed_service_location(pool, cust_id, branch_id, &format!("Rumah {idx}")).await;
        let sub_id = seed_active_subscription(
            pool,
            &format!("SUB-{suffix}-{idx}"),
            cust_id,
            loc_id,
            pkg_id,
        )
        .await;

        subs.push(sub_id);
    }

    (branch_id, subs[0], subs[1])
}

#[sqlx::test(migrations = "./migrations")]
async fn topology_hierarchy_and_odp_port_anti_race_and_release(pool: PgPool) {
    let (branch_id, sub1, sub2) = seed_branch_and_two_subscriptions(&pool).await;

    // Store OLT credential in encrypted_secrets
    let store = EncryptedSecretStore::new(pool.clone(), MasterKey::from_bytes([7u8; 32]));
    let secret = store
        .put_secret(
            Some(branch_id),
            "olt-jkt-01-ssh",
            SecretKind::OltCredential,
            &SecretString::new("s3cr3t-olt-pass").expect("secret"),
        )
        .await
        .expect("secret");

    let pop = create_pop(
        &pool,
        CreatePopInput {
            branch_id,
            code: "pop-jkt-01".into(),
            name: "POP Cyber 1".into(),
            address: Some("Gedung Cyber 1".into()),
            latitude: Some(Decimal::from_str("-6.241586").expect("lat")),
            longitude: Some(Decimal::from_str("106.826450").expect("lon")),
        },
    )
    .await
    .expect("pop");

    let olt = create_device(
        &pool,
        CreateDeviceInput {
            pop_id: pop.id,
            code: "olt-jkt-01".into(),
            name: "OLT ZTE C320 #1".into(),
            role: DeviceRole::Olt,
            vendor: "ZTE".into(),
            model: Some("C320".into()),
            management_ip: "10.20.0.10".into(),
            credential_secret_id: Some(secret.id),
        },
    )
    .await
    .expect("olt");
    assert_eq!(olt.credential_secret_id, Some(secret.id));

    let pon = create_olt_pon_port(
        &pool,
        CreateOltPonPortInput {
            olt_device_id: olt.id,
            slot_number: 1,
            port_number: 2,
            label: "gpon-olt_1/1/2".into(),
            max_onts: Some(128),
        },
    )
    .await
    .expect("pon");

    let odc = create_odc(
        &pool,
        CreateOdcInput {
            pop_id: pop.id,
            olt_pon_port_id: Some(pon.id),
            code: "odc-jkt-01".into(),
            name: "ODC Kuningan 01".into(),
            splitter_ratio: "1:4".into(),
            port_capacity: Some(4),
            latitude: Some(Decimal::from_str("-6.230000").expect("lat")),
            longitude: Some(Decimal::from_str("106.830000").expect("lon")),
            address: Some("Jl. Rasuna Said".into()),
        },
    )
    .await
    .expect("odc");

    let odp = create_odp(
        &pool,
        CreateOdpInput {
            odc_id: odc.id,
            code: "odp-jkt-01-01".into(),
            name: "ODP Gang Melati 01".into(),
            splitter_ratio: "1:8".into(),
            port_capacity: Some(8),
            latitude: Some(Decimal::from_str("-6.231200").expect("lat")),
            longitude: Some(Decimal::from_str("106.831500").expect("lon")),
            address: Some("Tiang #14".into()),
        },
    )
    .await
    .expect("odp");

    // Concurrent race condition test on ODP port 1
    let (r1, r2) = tokio::join!(
        assign_odp_port(
            &pool,
            AssignOdpPortInput {
                subscription_id: sub1,
                odp_id: odp.id,
                port_number: 1,
                onu_serial: Some("ZTEG11111111".into()),
            }
        ),
        assign_odp_port(
            &pool,
            AssignOdpPortInput {
                subscription_id: sub2,
                odp_id: odp.id,
                port_number: 1,
                onu_serial: Some("ZTEG22222222".into()),
            }
        )
    );

    let (winner, loser) = match (r1, r2) {
        (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e),
        other => panic!("expected exactly 1 winner and 1 conflict error, got {other:?}"),
    };
    assert!(
        matches!(loser, DbError::Conflict(_)),
        "expected Conflict error on concurrent ODP port assignment, got {loser:?}"
    );

    // Port exceeding ODP capacity (9 > 8) must fail with Validation
    let over_cap = assign_odp_port(
        &pool,
        AssignOdpPortInput {
            subscription_id: if winner.subscription_id == sub1 {
                sub2
            } else {
                sub1
            },
            odp_id: odp.id,
            port_number: 9,
            onu_serial: None,
        },
    )
    .await;
    assert!(matches!(over_cap, Err(DbError::Validation(_))));

    // Release winner and re-assign port 1 to the other subscription
    let released = release_odp_assignment(&pool, winner.id)
        .await
        .expect("release");
    assert_eq!(released.status, "released");

    let other_sub = if winner.subscription_id == sub1 {
        sub2
    } else {
        sub1
    };
    let reassigned = assign_odp_port(
        &pool,
        AssignOdpPortInput {
            subscription_id: other_sub,
            odp_id: odp.id,
            port_number: 1,
            onu_serial: Some("ZTEG33333333".into()),
        },
    )
    .await
    .expect("re-assign after release");
    assert_eq!(reassigned.status, "active");
    assert_eq!(reassigned.port_number, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn ipam_ipv4_static_and_ipv6_pd_anti_overlap_and_release(pool: PgPool) {
    let (branch_id, sub1, sub2) = seed_branch_and_two_subscriptions(&pool).await;

    let v4_parent = create_ipam_prefix(
        &pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: None,
            name: "JKT IPv4 Block".into(),
            prefix: "103.10.20.0/24".into(),
            purpose: IpamPurpose::Container,
            pool_name: None,
            gateway: Some("103.10.20.1".into()),
            vlan_id: Some(100),
        },
    )
    .await
    .expect("v4 parent");

    let v4_static_pool = create_ipam_prefix(
        &pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: Some(v4_parent.id),
            name: "JKT Static IPv4 Pool".into(),
            prefix: "103.10.20.0/26".into(),
            purpose: IpamPurpose::StaticIpv4,
            pool_name: Some("POOL-JKT-STATIC".into()),
            gateway: Some("103.10.20.1".into()),
            vlan_id: Some(100),
        },
    )
    .await
    .expect("v4 static pool");

    // Concurrent race on exact same static IPv4
    let (a1, a2) = tokio::join!(
        allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v4_static_pool.id,
                subscription_id: sub1,
                allocated_cidr: "103.10.20.10/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            }
        ),
        allocate_ipam(
            &pool,
            AllocateIpamInput {
                prefix_id: v4_static_pool.id,
                subscription_id: sub2,
                allocated_cidr: "103.10.20.10/32".into(),
                allocation_kind: AllocationKind::StaticIpv4,
            }
        )
    );
    let (winner_v4, loser_v4) = match (a1, a2) {
        (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e),
        other => panic!("expected 1 winner + 1 conflict on static IPv4 race, got {other:?}"),
    };
    assert!(
        matches!(loser_v4, DbError::Conflict(_)),
        "expected Conflict on duplicate static IPv4, got {loser_v4:?}"
    );

    // Allocation outside parent prefix must fail validation
    let outside = allocate_ipam(
        &pool,
        AllocateIpamInput {
            prefix_id: v4_static_pool.id,
            subscription_id: sub2,
            allocated_cidr: "103.10.20.200/32".into(),
            allocation_kind: AllocationKind::StaticIpv4,
        },
    )
    .await;
    assert!(matches!(outside, Err(DbError::Validation(_))));

    // Release and reallocate static IPv4
    let rel = release_ipam_allocation(&pool, winner_v4.id)
        .await
        .expect("release v4");
    assert_eq!(rel.status, "released");
    let realloc = allocate_ipam(
        &pool,
        AllocateIpamInput {
            prefix_id: v4_static_pool.id,
            subscription_id: sub2,
            allocated_cidr: "103.10.20.10/32".into(),
            allocation_kind: AllocationKind::StaticIpv4,
        },
    )
    .await
    .expect("reallocate after release");
    assert_eq!(realloc.status, "active");

    // IPv6 PD overlapping prefix exclusion test
    let v6_pd_pool = create_ipam_prefix(
        &pool,
        CreateIpamPrefixInput {
            branch_id,
            pop_id: None,
            parent_prefix_id: None,
            name: "JKT IPv6 PD Pool".into(),
            prefix: "2001:db8:abcd::/48".into(),
            purpose: IpamPurpose::Ipv6Pd,
            pool_name: Some("POOL-JKT-V6PD".into()),
            gateway: None,
            vlan_id: Some(106),
        },
    )
    .await
    .expect("v6 pd pool");

    let pd1 = allocate_ipam(
        &pool,
        AllocateIpamInput {
            prefix_id: v6_pd_pool.id,
            subscription_id: sub1,
            allocated_cidr: "2001:db8:abcd:0100::/56".into(),
            allocation_kind: AllocationKind::Ipv6Pd,
        },
    )
    .await
    .expect("pd1");
    assert_eq!(pd1.allocated_cidr, "2001:db8:abcd:100::/56");

    // Overlapping /64 inside already-allocated /56 MUST be rejected by GiST exclusion constraint
    let overlap_pd = allocate_ipam(
        &pool,
        AllocateIpamInput {
            prefix_id: v6_pd_pool.id,
            subscription_id: sub2,
            allocated_cidr: "2001:db8:abcd:0101::/64".into(),
            allocation_kind: AllocationKind::Ipv6Pd,
        },
    )
    .await;
    assert!(
        matches!(overlap_pd, Err(DbError::Conflict(_))),
        "expected Conflict on overlapping IPv6 PD, got {overlap_pd:?}"
    );
}
