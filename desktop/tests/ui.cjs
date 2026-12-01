const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const byId = new Map();
const element = id => {
  if (!byId.has(id)) byId.set(id, { textContent: '', hidden: false, focus() {}, removeAttribute(name) { delete this[name]; }, addEventListener(name, fn) { this[name] = fn; } });
  return byId.get(id);
};
const root = path.join(__dirname, '../ui');
const dialogs = [null, '/fixture/source', '/fixture/destination'];
let calls = 0;
let reject = false;
let finish;
let cancelCalls = 0;
const controls = [{}, {}, {}];
const context = {
  document: { getElementById: element, querySelectorAll: () => controls },
  window: { __TAURI__: { dialog: { open: async () => dialogs.shift() }, core: { Channel: class {}, invoke: async (name, args) => {
    if (name === 'cancel_preview') { cancelCalls++; finish(null); return; }
    assert.equal(name, 'preview');
    assert.equal(args.input, '/fixture/source');
    assert.equal(args.output, '/fixture/destination');
    calls++;
    args.progress?.onmessage({ phase: 'hashing', done: 2, total: 3 });
    if (calls === 1) return new Promise(resolve => { finish = resolve; });
    if (reject) throw 'Destination is not writable';
    return { media: 3, sidecars: 1, duplicate_files: 1, media_bytes: 4096, available_bytes: 100 };
  } } } },
};
(async () => {
  vm.runInNewContext(fs.readFileSync(path.join(root, 'app.js'), 'utf8'), context);
  assert.equal(element('analyze').disabled, true);
  await element('source').click();
  assert.equal(element('analyze').disabled, true);
  await element('source').click();
  await element('destination').click();
  assert.equal(element('analyze').disabled, false);
  const running = element('planner').submit({ preventDefault() {} });
  assert.equal(element('analyze').disabled, true);
  assert.equal(element('scan-progress').value, 2);
  await element('cancel').click();
  await running;
  assert.equal(cancelCalls, 1);
  assert.match(element('status').textContent, /cancelled/);
  assert.equal(element('results').hidden, true);
  await element('planner').submit({ preventDefault() {} });
  assert.equal(calls, 2);
  assert.equal(element('results').hidden, false);
  assert.match(element('space-warning').textContent, /Not enough/);
  reject = true;
  await element('planner').submit({ preventDefault() {} });
  assert.equal(element('results').hidden, true);
  assert.match(element('error').textContent, /not writable/);
  assert.equal(element('analyze').disabled, false);
  console.log('Folder selection, cancellation, preview, space warning and error recovery passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
