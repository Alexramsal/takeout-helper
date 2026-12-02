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
const archives = ['/fixture/takeout-001.zip', '/fixture/takeout-003.zip'];
const destination = '/fixture/library';
const source = '/fixture/work/Google Photos';
const calls = [];
let reject = true;
const core = { Channel: class {}, async invoke(name, args) {
  calls.push(name);
  if (name === 'inspect_archives') {
    assert.deepEqual([...args.archives], archives);
    return { parts: archives.map(path => ({ name: path.split('/').pop(), bytes: 42 })), bytes: 100, available_bytes: 200 };
  }
  if (name === 'preview_archives') {
    assert.deepEqual([...args.archives], archives);
    assert.equal(args.output, destination);
    args.progress.onmessage({ phase: 'extracting' });
    assert.equal(el('extract-progress').hidden, false);
    assert.equal(el('results').hidden, true);
    if (reject) throw Error('Archive is unreadable');
    args.progress.onmessage({ phase: 'hashing', done: 1, total: 1 });
    assert.equal(el('extract-progress').hidden, true);
    return { source, plan: { media: 1, photos: 1, videos: 0, sidecars: 1, duplicate_files: 0, analysis_errors: 0,
      media_bytes: 5, available_bytes: 100, undated: 0, timeline: [], album_entries: 0, album_bytes: 0, unique_bytes: 5 } };
  }
  assert.equal(name, 'copy_and_verify');
  assert.equal(args.input, source);
  assert.equal(args.output, destination);
  return null; // Native confirmation declined.
}};
const dialog = { async open(options) {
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
  await el('planner').submit({ preventDefault() {} });
  assert.match(el('error').textContent, /unreadable/);
  assert.equal(el('results').hidden, true);
  reject = false;
  await el('planner').submit({ preventDefault() {} });
  assert.equal(el('results').hidden, false);
  assert.deepEqual(calls, ['inspect_archives', 'preview_archives', 'preview_archives']);
  await el('copy-and-verify').click();
  assert.match(el('status').textContent, /declined/);
  assert.equal(el('verified-results').hidden, true);
  console.log('ZIP selection, preflight, extraction states, failure recovery, preview and separate confirmation passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
