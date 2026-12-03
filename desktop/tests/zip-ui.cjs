const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const elements = new Map();
const node = () => ({ textContent: '', children: [], hidden: true, focus() {},
  setAttribute(name, value) { this[name] = value; }, removeAttribute(name) { delete this[name]; },
  addEventListener(name, fn) { this[name] = fn; },
  replaceChildren(...children) { this.children = children; },
  append(...children) { this.children.push(...children); },
});
function el(id) {
  if (!elements.has(id)) elements.set(id, node());
  return elements.get(id);
}
let archives = ['/fixture/takeout-001.zip', '/fixture/takeout-003.zip'];
const destination = '/fixture/library';
const source = '/fixture/work/Google Photos';
const calls = [];
let reject = true;
let confirm = true;
const core = { Channel: class {}, async invoke(name, args) {
  calls.push(name);
  if (name === 'inspect_archives') {
    assert.deepEqual([...args.archives], archives);
    return { parts: archives.map(path => ({ name: path.split('/').pop(), bytes: 42 })), bytes: 100, available_bytes: 200 };
  }
  if (name === 'preview_archives') {
    assert.deepEqual([...args.archives], archives);
    assert.equal(args.output, destination);
    args.progress.onmessage({ phase: 'extracting', done: 50, total: 100, files_done: 1, files_total: 4,
      part: 'takeout-003.zip', folder: 'Google Photos/2020', working_folder: '/tmp/work' });
    assert.equal(el('planner').hidden, true);
    assert.equal(el('extract-progress').hidden, false);
    assert.equal(el('extract-bar').value, 50);
    assert.equal(el('extract-bar').max, 100);
    assert.match(el('extract-label').textContent, /50%.*1.*4/);
    assert.match(el('extract-location').textContent, /\/tmp\/work/);
    assert.match(el('extract-location').textContent, /\/fixture\/library/);
    assert.match(el('extract-current').textContent, /takeout-003\.zip.*Google Photos\/2020/);
    assert.equal(el('results').hidden, true);
    if (reject) throw Error('Archive is unreadable');
    args.progress.onmessage({ phase: 'hashing', done: 1, total: 1 });
    assert.equal(el('extract-progress').hidden, true);
    return { source, plan: { media: 1, photos: 1, videos: 0, sidecars: 1, duplicate_files: 0, analysis_errors: 0,
      media_bytes: 5, available_bytes: 100, undated: 0, timeline: [], album_entries: 0, album_bytes: 0, unique_bytes: 5 } };
  }
  if (name === 'export_execution_log') {
    assert.ok(args.events.some(event => event.phase === 'analysis_error' && event.detail.includes('Archive is unreadable')));
    return '/fixture/takeout-execution-2.json';
  }
  assert.equal(name, 'copy_and_verify');
  assert.equal(args.input, source);
  assert.equal(args.output, destination);
  return null; // Native confirmation declined.
}};
const dialog = { async confirm(message) { assert.match(message, /temporary/); return confirm; }, async open(options) {
  if (options.directory) return destination;
  assert.equal(options.multiple, true);
  return archives;
}};
(async () => {
  const ui = path.join(__dirname, '../ui');
  const markup = fs.readFileSync(path.join(ui, 'index.html'), 'utf8');
  assert.match(markup, /id="choose-archives"/);
  el('layout').value = 'chronological';
  vm.runInNewContext(fs.readFileSync(path.join(ui, 'app.js'), 'utf8'), {
    document: { getElementById: el, createElement: node, querySelectorAll: () => [] }, window: { __TAURI__: { core, dialog } },
  });
  await el('choose-archives').click();
  assert.equal(el('archive-review').hidden, false);
  assert.match(el('archive-warning').textContent, /may be missing/i);
  assert.equal(el('analyze').disabled, true);
  await el('destination').click();
  assert.equal(el('analyze').disabled, false);
  confirm = false;
  await el('planner').submit({ preventDefault() {} });
  assert.deepEqual(calls, ['inspect_archives']);
  assert.match(el('status').textContent, /not started/);
  confirm = true;
  await el('planner').submit({ preventDefault() {} });
  assert.match(el('error').textContent, /unreadable/);
  assert.equal(el('results').hidden, true);
  reject = false;
  await el('planner').submit({ preventDefault() {} });
  assert.equal(el('results').hidden, false);
  assert.deepEqual(calls, ['inspect_archives', 'preview_archives', 'preview_archives']);
  await el('execution-log').click();
  assert.match(el('execution-log-status').textContent, /takeout-execution-2\.json/);
  await el('copy-and-verify').click();
  assert.match(el('status').textContent, /declined/);
  assert.equal(el('verified-results').hidden, true);
  archives = ['/fixture/takeout-001(1).zip', '/fixture/takeout-003 (2).ZIP'];
  await el('choose-archives').click();
  assert.match(el('archive-warning').textContent, /may be missing/i);
  archives = ['/fixture/takeout-001(1).zip', '/fixture/takeout-002 (2).ZIP'];
  await el('choose-archives').click();
  assert.equal(el('archive-warning').textContent, '');
  console.log('ZIP selection, preflight, extraction states, failure recovery, preview and separate confirmation passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
