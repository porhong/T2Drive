// Collects the licences of every library inside T2Drive into THIRD-PARTY-LICENSES.txt, which the
// installer includes. Run after changing dependencies: npm run licenses
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const TARGET = 'x86_64-pc-windows-msvc';

/** Name, version, stated licence, home page and folder of each crate that ends up in the app. */
function crates() {
  const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', TARGET];
  const meta = JSON.parse(execFileSync('cargo', args, { cwd: root, maxBuffer: 1 << 28, encoding: 'utf8' }));
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const own = new Set(meta.workspace_members);
  const seen = new Set();
  const visit = (id) => {
    if (seen.has(id)) return;
    seen.add(id);
    for (const dep of nodes.get(id).deps) {
      // Not what only tests and build scripts use.
      if (dep.dep_kinds.some((k) => k.kind === null)) visit(dep.pkg);
    }
  };
  own.forEach(visit);
  return [...seen]
    .filter((id) => !own.has(id))
    .map((id) => packages.get(id))
    .map((p) => ({
      name: p.name,
      version: p.version,
      licence: p.license ?? 'see its licence file',
      home: p.repository ?? `https://crates.io/crates/${p.name}`,
      dir: dirname(p.manifest_path),
    }));
}

/** The same for npm packages. */
function modules() {
  const lock = JSON.parse(readFileSync(join(root, 'package-lock.json'), 'utf8'));
  return Object.entries(lock.packages)
    .filter(([path, p]) => path && !p.dev && !p.optional)
    .flatMap(([path]) => {
      const dir = join(root, path);
      let p;
      try {
        p = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
      } catch {
        return []; // An optional peer that is not installed.
      }
      const home = typeof p.repository === 'string' ? p.repository : p.repository?.url;
      return [{ name: p.name, version: p.version, licence: p.license ?? 'see its licence file', home: home ?? p.homepage ?? '', dir }];
    });
}

const texts = new Map();
const without = [];
const all = [...crates(), ...modules()].sort((a, b) => a.name.localeCompare(b.name, 'en') || a.version.localeCompare(b.version, 'en'));
for (const item of all) {
  const files = readdirSync(item.dir)
    .filter((f) => /^(licen[cs]e|copying|copyright|notice|unlicense)/i.test(f) && statSync(join(item.dir, f)).isFile())
    .sort();
  if (files.length === 0) without.push(item);
  for (const file of files) {
    const text = readFileSync(join(item.dir, file), 'utf8').replace(/\r\n/g, '\n').replace(/[ \t]+$/gm, '').trim();
    // The same text, however its lines are broken, is written once.
    const key = text.replace(/\s+/g, ' ');
    if (!texts.has(key)) texts.set(key, { text, users: [] });
    texts.get(key).users.push(`${item.name} ${item.version}`);
  }
}

const line = '='.repeat(80);
const out = [
  'Licences of the libraries in T2Drive',
  '',
  'THIRD-PARTY.md covers the programs and the font that come with it. This file is made by',
  'scripts/licenses.mjs. The source code of each library is at the address beside its name.',
  '',
  ...all.map((i) => `${i.name} ${i.version} (${i.licence}) ${i.home}`.trimEnd()),
  '',
  ...(without.length ? ['These state their licence above, but come without a copy of it:', without.map((i) => `${i.name} ${i.version}`).join(', '), ''] : []),
  ...[...texts.values()].flatMap(({ text, users }) => [line, users.join(', '), line, '', text, '']),
];
writeFileSync(join(root, 'THIRD-PARTY-LICENSES.txt'), out.join('\n'));
console.log(`${all.length} libraries, ${texts.size} different texts, ${without.length} without a copy`);
