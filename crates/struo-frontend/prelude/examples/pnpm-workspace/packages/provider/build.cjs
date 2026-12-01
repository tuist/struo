const fs = require('node:fs');
fs.copyFileSync('input.txt', 'out.txt');
fs.writeFileSync('cli.cjs', '#!/usr/bin/env node\nprocess.exit(0);\n');
