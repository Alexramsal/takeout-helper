'use strict';
const { dialog, core } = window.__TAURI__;
const get = id => document.getElementById(id);
const folders = { source: null, destination: null };
const controls = document.querySelectorAll('#planner button');
let busy = false;
let cancellation;

function updateControls() {
  for (const control of controls) control.disabled = busy;
  get('analyze').disabled = busy || !folders.source || !folders.destination;
}

for (const kind of Object.keys(folders)) {
  get(kind).addEventListener('click', async () => {
    get('error').textContent = '';
    try {
      const folder = await dialog.open({ directory: true, multiple: false, title: `Choose ${kind} folder` });
      if (typeof folder !== 'string') return;
      folders[kind] = folder;
      get(`${kind}-path`).textContent = folder;
      get('results').hidden = true;
      get('status').textContent = `${kind === 'source' ? 'Source' : 'Destination'} folder selected.`;
      updateControls();
    } catch (error) {
      get('error').textContent = String(error);
    }
  });
}

get('cancel').addEventListener('click', () => {
  if (!busy || cancellation || get('cancel').disabled) return;
  get('cancel').disabled = true;
  get('status').textContent = 'Cancelling analysis…';
  cancellation = core.invoke('cancel_preview').catch(error => {
    get('error').textContent = String(error);
    cancellation = null;
    if (busy) get('cancel').disabled = false;
  });
});

get('planner').addEventListener('submit', async event => {
  event.preventDefault();
  if (busy || !folders.source || !folders.destination) return;
  busy = true;
  updateControls();
  get('results').hidden = true;
  get('error').textContent = '';
  get('status').textContent = 'Analyzing folders. No files are being written.';
  get('scan').hidden = false;
  get('cancel').hidden = false;
  const bar = get('scan-progress');
  const progress = new core.Channel();
  let receiving = true;
  progress.onmessage = ({ phase, done, total }) => {
    if (!receiving || cancellation) return;
    if (get('cancel').disabled) {
      get('cancel').disabled = false;
      get('cancel').focus();
    }
    if (phase === 'hashing') {
      bar.max = Math.max(total, 1);
      bar.value = done;
      get('scan-label').textContent = `Checking media: ${done} of ${total}`;
    } else {
      bar.removeAttribute('value');
      get('scan-label').textContent = 'Finding media and sidecars…';
    }
  };
  get('cancel').disabled = true;
  bar.removeAttribute('value');
  get('scan-label').textContent = 'Starting analysis…';
  try {
    const plan = await core.invoke('preview', { input: folders.source, output: folders.destination, progress });
    if (plan === null) {
      get('status').textContent = 'Analysis cancelled. You can analyze the same folders again.';
      return;
    }
    const metrics = get('metrics');
    metrics.textContent = `Media: ${plan.media} · JSON sidecars: ${plan.sidecars} · Duplicates: ${plan.duplicate_files}\n`
      + `Media data: ${plan.media_bytes.toLocaleString()} bytes · Free space: ${plan.available_bytes.toLocaleString()} bytes`;
    const warning = plan.media_bytes > plan.available_bytes
      ? 'Not enough free space for the estimated media data.'
      : 'Media estimate fits. Filesystem overhead and future space changes are not included.';
    get('space-warning').textContent = warning;
    renderTimeline(plan.timeline, plan.undated);
    get('results').hidden = false;
    get('status').textContent = `Plan ready. ${plan.media} media files. ${warning}`;
  } catch (error) {
    get('status').textContent = '';
    get('error').textContent = String(error);
  } finally {
    receiving = false;
    await cancellation;
    cancellation = null;
    busy = false;
    get('scan').hidden = true;
    get('cancel').hidden = true;
    get('cancel').disabled = true;
    updateControls();
    get('analyze').focus();
  }
});

updateControls();

function renderTimeline(years, undated) {
  const content = get('years');
  content.replaceChildren();
  get('timeline-note').textContent = `Files without a date: ${undated}`;
  for (const { year, months } of years) {
    const heading = document.createElement('h4');
    heading.textContent = String(year);
    const list = document.createElement('ul');
    for (const { month, count, bytes } of months) {
      const item = document.createElement('li');
      item.textContent = `${String(month).padStart(2, '0')}: ${count} files, ${bytes.toLocaleString('en')} bytes`;
      list.append(item);
    }
    content.append(heading, list);
  }
}
