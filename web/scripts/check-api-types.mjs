import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(scriptDir, '..');
const openApiPath = path.join(rootDir, 'openapi.json');
const committedPath = path.join(rootDir, 'src', 'api', 'schema.d.ts');
const tmpPath = path.join(os.tmpdir(), `telcore-schema-${process.pid}.d.ts`);

try {
  execFileSync(
    process.platform === 'win32' ? 'npx.cmd' : 'npx',
    ['--no-install', 'openapi-typescript', openApiPath, '-o', tmpPath],
    { cwd: rootDir, stdio: 'pipe' },
  );

  const generated = fs.readFileSync(tmpPath, 'utf8');
  const committed = fs.readFileSync(committedPath, 'utf8');

  if (generated !== committed) {
    console.error(
      'ERROR: web/src/api/schema.d.ts is out of sync with web/openapi.json. Run `npm run generate:api` (or `just openapi-sync`).',
    );
    process.exit(1);
  }
  console.log('OK: web/src/api/schema.d.ts is in sync with web/openapi.json');
} finally {
  if (fs.existsSync(tmpPath)) {
    fs.unlinkSync(tmpPath);
  }
}
