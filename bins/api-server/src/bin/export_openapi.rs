fn main() {
    let spec = api_server::openapi::openapi_spec();
    let json = serde_json::to_string_pretty(&spec).expect("serialize OpenAPI 3.1 spec");
    println!("{json}");
}
