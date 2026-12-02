const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const byId = new Map();
const node = () => ({ textContent: '', hidden: false, children: [], focus() {},
  setAttribute(name, value) { this[name] = value; }, removeAttribute(name) { delete this[name]; }, addEventListener(name, fn) { this[name] = fn; },
  replaceChildren(...children) { this.children = children; },
  append(...children) { this.children.push(...children); },
});
const element = id => {
  if (!byId.has(id)) byId.set(id, node());
  return byId.get(id);
};
const root = path.join(__dirname, '../ui');
const markup = fs.readFileSync(path.join(root, 'index.html'), 'utf8');
assert.match(markup, /id="workflow"/);
assert.match(markup, /class="review-columns"/);
assert.doesNotMatch(markup, /Copiar y verificar/);
const dialogs = [null, '/fixture/source', '/fixture/destination'];
let calls = 0;
let reject = false;
let finish;
let cancelCalls = 0;
let exportCalls = 0;
let notifyExport;
let finishPause;
let pauseCalls = 0;
const resultActions = [];
const controls = [{}, {}, {}];
const context = {
  document: { getElementById: element, createElement: node, querySelectorAll: () => controls },
  window: { __TAURI__: { dialog: { open: async () => dialogs.shift() }, core: { Channel: class {}, invoke: async (name, args) => {
    if (name === 'cancel_preview') { cancelCalls++; finish(null); return; }
    if (name === 'pause_export') { pauseCalls++; finishPause({ paused: true }); return true; }
    if (name === 'open_destination' || name === 'export_report') {
      resultActions.push([name, args]);
      return name === 'export_report' ? '/fixture/reports/takeout-report-2.json' : undefined;
    }
    if (name === 'copy_and_verify') {
      assert.equal(args.input, '/fixture/source');
      assert.equal(args.output, '/fixture/destination');
      assert.equal(args.layout, 'both');
      assert.equal(args.writeCaptureDate, true);
      exportCalls++;
      notifyExport = args.progress.onmessage;
      if (exportCalls === 1) return null;
      args.progress.onmessage('copying');
      assert.equal(element('export-progress').hidden, false);
      assert.match(element('status').textContent, /^Copying/);
      assert.equal(element('copy-phase').textContent, 'Copy · In progress');
      if (exportCalls === 4) return new Promise(resolve => { finishPause = resolve; });
      args.progress.onmessage('verifying');
      assert.match(element('status').textContent, /^Verifying/);
      assert.equal(element('copy-phase').textContent, 'Copy · Complete');
      assert.equal(element('verify-phase').textContent, 'Verify SHA-256 · In progress');
      assert.doesNotMatch(element('status').textContent, /entries verified/);
      if (exportCalls === 3) throw 'Export finished, but verification found issues';
      return { copied: 2, reused: exportCalls === 5 ? 1 : 0, verified: 4 };
    }
    assert.equal(name, 'preview');
    assert.equal(args.input, '/fixture/source');
    assert.equal(args.output, '/fixture/destination');
    calls++;
    args.progress?.onmessage({ phase: 'hashing', done: 2, total: 3 });
    if (calls === 1) return new Promise(resolve => { finish = resolve; });
    if (reject) throw 'Destination is not writable';
    return { media: 3, photos: 2, videos: 1, analysis_errors: 1, sidecars: 1, duplicate_files: 1, media_bytes: 4096, available_bytes: 2500,
      album_entries: 2, album_bytes: 2000, unique_bytes: 3000, undated: 0, timeline: [{ year: 2020, months: [{ month: 1, count: 2, bytes: 2048 }, { month: 2, count: 1, bytes: 2048 }] }]
    };
  } } } },
};
(async () => {
  element('layout').value = 'chronological';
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
  assert.match(element('metrics').textContent, /Photos: 2.*Videos: 1/);
  assert.match(element('metrics').textContent, /Analysis errors: 1/);
  assert.match(element('space-warning').textContent, /Not enough/);
  const [year, months] = element('years').children;
  assert.equal(year.textContent, '2020');
  assert.deepEqual(months.children.map(month => month.textContent), ['01: 2 files, 2,048 bytes', '02: 1 files, 2,048 bytes']);
  assert.equal(element('timeline-note').textContent, 'Files without a date: 0');
  assert.match(element('layout-preview').textContent, /3 chronological files/);
  element('layout').value = 'albums';
  element('layout').change();
  assert.match(element('layout-preview').textContent, /2 album files.*1 without an album/);
  assert.equal(element('timeline').hidden, true);
  assert.match(element('space-warning').textContent, /estimate fits/);
  element('layout').value = 'both';
  element('layout').change();
  assert.match(element('layout-preview').textContent, /2 chronological files.*2 album links/);
  assert.equal(element('timeline').hidden, false);
  assert.match(element('space-warning').textContent, /Not enough/);
  assert.match(element('metadata-preview').textContent, /Preserve/);
  element('write-capture-date').checked = true;
  element('write-capture-date').change();
  assert.match(element('metadata-preview').textContent, /new JPEG copies only/);
  assert.equal(exportCalls, 0);
  const exportButton = element('copy-and-verify');
  const exporting = exportButton.click();
  assert.equal(exportButton.disabled, true);
  await exportButton.click();
  await exporting;
  assert.equal(exportCalls, 1);
  assert.match(element('status').textContent, /declined.*No files were written/);
  await exportButton.click();
  notifyExport('verifying');
  assert.match(element('status').textContent, /Copied: 2.*verified: 4/);
  assert.equal(element('export-progress').hidden, true);
  assert.equal(element('verified-results').hidden, false);
  await element('open-destination').click();
  await element('export-report').click();
  assert.deepEqual(resultActions, [['open_destination', undefined], ['export_report', undefined]]);
  assert.match(element('result-status').textContent, /takeout-report-2.json/);
  await exportButton.click();
  assert.match(element('error').textContent, /verification found issues/);
  assert.equal(element('verified-results').hidden, true);
  assert.equal(element('status').textContent, '');
  assert.equal(element('export-progress').hidden, true);
  const pausing = exportButton.click();
  const pause = element('pause-export');
  assert.equal(pause.disabled, false);
  await pause.click();
  await pausing;
  assert.equal(pauseCalls, 1);
  assert.match(element('status').textContent, /paused.*completed copies/i);
  assert.match(exportButton.textContent, /Resume and verify/);
  await exportButton.click();
  assert.match(element('status').textContent, /Reused: 1.*verified: 4/);
  element('write-capture-date').checked = false;
  element('write-capture-date').change();
  assert.match(element('metadata-preview').textContent, /Preserve/);
  assert.equal(calls, 2);
  reject = true;
  await element('planner').submit({ preventDefault() {} });
  assert.equal(element('results').hidden, true);
  assert.match(element('error').textContent, /not writable/);
  assert.equal(element('analyze').disabled, false);
  console.log('Folder selection, cancellation, layout and metadata previews, space warnings, export confirmation, progress phases and verification errors passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
