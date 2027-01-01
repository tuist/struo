set -euo pipefail
: "${OUT_DIR:?use a separate local NativeLink output directory}"
project=$(mktemp -d)
mkdir "$project/src" "$project/rules"
gh api repos/antirez/linenoise/tarball/80fd0569d166cd32886a640e58f3bf292807a3c0 | tar -xz --strip-components=1 -C "$project/src"
cp linenoise/root.star "$project/struo.star"
cp linenoise/build.star "$project/rules/"
node --input-type=module - "$project" <<'JS'
import { readFileSync, writeFileSync } from 'node:fs';
const files = ['struo.star', 'rules/build.star', 'src/example.c', 'src/linenoise.c', 'src/linenoise.h', 'src/LICENSE'];
const snapshot = Object.fromEntries(files.map(path => [path, readFileSync(`${process.argv[2]}/${path}`, 'utf8')]));
writeFileSync(`${process.env.OUT_DIR}/fixture.mjs`, `export default ${JSON.stringify(snapshot)};`);
JS
echo "$project"
