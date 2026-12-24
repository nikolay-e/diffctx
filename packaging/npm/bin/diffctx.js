#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const binaryName = process.platform === 'win32' ? 'diffctx.exe' : 'diffctx';
const binaryPath = path.join(__dirname, binaryName);

// npm 12 runs no install script of a dependency unless told to, so the first run installs what
// postinstall could not. Its output goes to stderr: stdout is the answer.
if (!fs.existsSync(binaryPath)) {
  const installer = path.join(__dirname, '..', 'install.js');
  spawnSync(process.execPath, [installer], { stdio: ['ignore', 2, 2] });
  if (!fs.existsSync(binaryPath)) {
    console.error(
      'diffctx: the native binary could not be downloaded.\n' +
        `Run "node ${installer}" as a user who can write there, ` +
        'or use "pip install diffctx" / "cargo install diffctx".'
    );
    process.exit(1);
  }
}

const result = spawnSync(binaryPath, process.argv.slice(2), { stdio: 'inherit' });
if (result.error) {
  console.error(`diffctx: ${result.error.message}`);
  process.exit(1);
}
process.exit(result.status === null ? 1 : result.status);
