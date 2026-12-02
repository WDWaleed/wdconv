import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const wdconv = require('../index.js');

const __dirname = dirname(fileURLToPath(import.meta.url));

test('directory -> EPUB matches Rust CLI byte-for-byte with SOURCE_DATE_EPOCH', async () => {
  process.env.SOURCE_DATE_EPOCH = '1700000000';
  const root = mkdtempSync(join(tmpdir(), 'wdconv-node-'));
  try {
    const inDir = join(root, 'book');
    mkdirSync(inDir);
    writeFileSync(join(inDir, '01.md'), '# Chapter One\n\nHello *Node*.\n', 'utf8');

    const nodeOut = join(root, 'node.epub');
    const summary = await wdconv.convert(inDir, nodeOut, {
      title: 'Parity Book',
      authors: ['Author'],
      toc: true,
    });
    assert.equal(summary.chapters, 1);
    const nodeBytes = readFileSync(nodeOut);
    assert.deepEqual(nodeBytes.subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

    const syncOut = join(root, 'sync.epub');
    wdconv.convertSync(inDir, syncOut, {
      title: 'Parity Book',
      authors: ['Author'],
      toc: true,
    });
    assert.deepEqual(readFileSync(syncOut), nodeBytes);

    const repoRoot = resolve(__dirname, '..', '..', '..');
    const cliName = process.platform === 'win32' ? 'wdconv.exe' : 'wdconv';
    const cliBin = [
      join(repoRoot, 'target', 'release', cliName),
      join(repoRoot, 'target', 'debug', cliName),
    ].find((p) => existsSync(p));

    if (cliBin) {
      const cliOut = join(root, 'cli.epub');
      execFileSync(cliBin, [
        '--v2',
        inDir,
        '--title',
        'Parity Book',
        '--author',
        'Author',
        '--output',
        cliOut,
      ]);
      assert.deepEqual(readFileSync(cliOut), nodeBytes);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('convertBytes async and sync produce EPUB, DOCX, and LaTeX', async () => {
  process.env.SOURCE_DATE_EPOCH = '1700000000';
  const md = '# In-Memory\n\nBody text.\n';

  const epub = await wdconv.convertBytes(md, 'markdown', 'epub', {
    title: 'Mem',
    authors: ['A'],
  });
  assert.deepEqual(epub.subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

  const docx = wdconv.convertBytesSync(Buffer.from(md, 'utf8'), 'markdown', 'docx', {
    title: 'Mem',
    authors: ['A'],
  });
  assert.deepEqual(docx.subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]));

  const latex = await wdconv.convertBytes(md, 'markdown', 'latex', {
    title: 'Mem',
    authors: ['A'],
  });
  assert.ok(latex.toString('utf8').includes('In-Memory'));
});

test('invalid inputs reject cleanly with Error', async () => {
  await assert.rejects(
    wdconv.convert('/nonexistent/path/for/wdconv', join(tmpdir(), 'bad.epub')),
    /Error/,
  );
  assert.throws(
    () => wdconv.convertBytesSync('hi', 'markdown', 'unknown_format_xyz'),
    /unknown output format/,
  );
});
