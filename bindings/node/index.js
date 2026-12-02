const { existsSync } = require('node:fs');
const { join } = require('node:path');

const candidates = [
  join(__dirname, 'wdconv.node'),
  join(__dirname, `wdconv.${process.platform}-${process.arch}.node`),
  join(__dirname, 'target', 'release', 'wdconv_node.dll'),
  join(__dirname, 'target', 'debug', 'wdconv_node.dll'),
  join(__dirname, 'target', 'release', 'libwdconv_node.so'),
  join(__dirname, 'target', 'debug', 'libwdconv_node.so'),
  join(__dirname, 'target', 'release', 'libwdconv_node.dylib'),
  join(__dirname, 'target', 'debug', 'libwdconv_node.dylib'),
];

const found = candidates.find((p) => existsSync(p));
if (!found) {
  throw new Error(
    `Unable to locate compiled wdconv native addon; checked:\n${candidates.join('\n')}`,
  );
}

module.exports = require(found);
