'use strict';
const { dialog, core } = window.__TAURI__;
const get = id => document.getElementById(id);
const folders = { source: null, destination: null };
const controls = document.querySelectorAll('#planner button');
let busy = false;
let cancellation;
let currentPlan;
let paused = false;
let pauseRequest;

function setPaused(value) {
  paused = value;
  const button = get('copy-and-verify');
  button.textContent = value ? 'Resume and verify' : 'Copy and verify';
}

for (const id of ['layout', 'write-capture-date']) {
  get(id).addEventListener('change', () => {
    if (paused) {
      setPaused(false);
      get('status').textContent = 'Options changed. Completed copies remain in the destination.';
    }
    if (currentPlan) renderExportPreview(currentPlan);
    updateControls();
  });
}

function setStep(step) {
  for (const name of ['prepare', 'review', 'export']) {
    const item = get(`${name}-step`);
    if (name === step) item.setAttribute('aria-current', 'step');
    else item.removeAttribute('aria-current');
  }
}

function renderExportPhases(copy, verify) {
  for (const [phase, label, state] of [['copy', 'Copy', copy], ['verify', 'Verify SHA-256', verify]]) {
    get(`${phase}-phase`).textContent = `${label} · ${state}`;
    get(`${phase}-track`).className = `track ${state === 'In progress' ? 'active' : state === 'Complete' ? 'complete' : ''}`;
  }
}

function hideVerifiedResults() {
  get('verified-results').hidden = true;
  get('result-status').textContent = '';
}

for (const [id, command] of [['open-destination', 'open_destination'], ['export-report', 'export_report']]) {
  get(id).addEventListener('click', async () => {
    if (busy || get('verified-results').hidden) return;
    busy = true;
    updateControls();
    get('error').textContent = '';
    get('result-status').textContent = '';
    try {
      const path = await core.invoke(command);
      if (path) get('result-status').textContent = `Report saved: ${path}`;
    } catch (error) {
      get('error').textContent = String(error);
    } finally {
      busy = false;
      updateControls();
      get(id).focus();
    }
  });
}

function updateControls() {
  for (const control of controls) control.disabled = busy;
  get('open-destination').disabled = busy;
  get('export-report').disabled = busy;
  get('analyze').disabled = busy || !folders.source || !folders.destination;
  get('layout').disabled = busy;
  get('write-capture-date').disabled = busy;
  get('copy-and-verify').disabled = busy || !currentPlan
    || !(get('layout').value === 'albums' ? currentPlan.album_entries : currentPlan.media);
}

for (const kind of Object.keys(folders)) {
  get(kind).addEventListener('click', async () => {
    if (busy) return;
    busy = true;
    updateControls();
    get('error').textContent = '';
    try {
      const folder = await dialog.open({ directory: true, multiple: false, title: `Choose ${kind} folder` });
      if (typeof folder !== 'string') return;
      folders[kind] = folder;
      get(`${kind}-path`).textContent = folder;
      get('results').hidden = true;
      currentPlan = null;
      hideVerifiedResults();
      setPaused(false);
      setStep('prepare');
      get('status').textContent = `${kind === 'source' ? 'Source' : 'Destination'} folder selected.`;
    } catch (error) {
      get('error').textContent = String(error);
    } finally {
      busy = false;
      updateControls();
      get(kind).focus();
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
  currentPlan = null;
  hideVerifiedResults();
  setPaused(false);
  get('error').textContent = '';
  setStep('prepare');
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
    metrics.textContent = `Photos: ${plan.photos} · Videos: ${plan.videos} · JSON sidecars: ${plan.sidecars} · Duplicates: ${plan.duplicate_files}\n`
      + `Analysis errors: ${plan.analysis_errors} (invalid or unreadable matched metadata)\n`
      + `Media data: ${plan.media_bytes.toLocaleString()} bytes · Free space: ${plan.available_bytes.toLocaleString()} bytes`;
    renderTimeline(plan.timeline, plan.undated);
    currentPlan = plan;
    renderExportPreview(plan);
    get('results').hidden = false;
    setStep('review');
    get('status').textContent = `Plan ready. Photos: ${plan.photos}. Videos: ${plan.videos}. Analysis errors: ${plan.analysis_errors}.`;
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

const pauseButton = get('pause-export');
pauseButton.addEventListener('click', () => {
  if (pauseButton.disabled || pauseRequest) return;
  pauseButton.disabled = true;
  get('status').textContent = 'Pausing after the current file or link…';
  pauseRequest = core.invoke('pause_export').catch(error => {
    get('error').textContent = String(error);
    if (!pauseButton.hidden) pauseButton.disabled = false;
  }).finally(() => { pauseRequest = null; });
});

get('copy-and-verify').addEventListener('click', async () => {
  if (get('copy-and-verify').disabled) return;
  busy = true;
  updateControls();
  get('error').textContent = '';
  hideVerifiedResults();
  get('status').textContent = 'Confirm the export to start copying and verification.';
  const bar = get('export-progress');
  const progress = new core.Channel();
  let receiving = true;
  progress.onmessage = phase => {
    if (!receiving) return;
    if (phase === 'copying') {
      setStep('export');
      renderExportPhases('In progress', 'Pending');
      get('status').textContent = 'Copying files…';
      pauseButton.hidden = false;
      pauseButton.disabled = false;
    } else if (phase === 'verifying') {
      renderExportPhases('Complete', 'In progress');
      get('status').textContent = 'Verifying library hashes…';
      pauseButton.hidden = true;
      pauseButton.disabled = true;
    } else {
      return;
    }
    bar.hidden = false;
  };
  try {
    const result = await core.invoke('copy_and_verify', {
      input: folders.source, output: folders.destination, layout: get('layout').value,
      writeCaptureDate: get('write-capture-date').checked, progress,
    });
    if (result?.paused) {
      setPaused(true);
      get('status').textContent = 'Copy paused. Completed copies were kept. Resume and verify to continue.';
      return;
    }
    if (result !== null) {
      setPaused(false);
      get('copied-total').textContent = String(result.copied);
      get('reused-total').textContent = String(result.reused);
      get('verified-total').textContent = String(result.verified);
      get('verified-results').hidden = false;
    } else {
      setStep('review');
    }
    get('status').textContent = result === null ? 'Export declined. No files were written.'
      : `Copied: ${result.copied}. Reused: ${result.reused}. Library entries verified: ${result.verified}.`;
  } catch (error) {
    get('status').textContent = '';
    get('error').textContent = String(error);
  } finally {
    receiving = false;
    bar.hidden = true;
    pauseButton.hidden = true;
    pauseButton.disabled = true;
    await pauseRequest;
    busy = false;
    updateControls();
    get(get('verified-results').hidden ? 'copy-and-verify' : 'open-destination').focus();
  }
});

hideVerifiedResults();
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

function renderExportPreview(plan) {
  const layout = get('layout').value;
  let bytes = plan.media_bytes;
  let description = `${plan.media} chronological files.`;
  if (layout === 'albums') {
    bytes = plan.album_bytes;
    description = `${plan.album_entries} album files; ${plan.media - plan.album_entries} without an album will be skipped.`;
  } else if (layout === 'both') {
    bytes = plan.unique_bytes;
    description = `${plan.media - plan.duplicate_files} chronological files and ${plan.album_entries} album links. Album links require filesystem support.`;
  }
  get('timeline').hidden = layout === 'albums';
  get('layout-path').textContent = { chronological: 'YYYY/MM/ · date-unknown/', albums: 'Albums/<name>/', both: 'YYYY/MM/ · date-unknown/ · Albums/<name>/' }[layout];
  get('layout-preview').textContent = `${description} Estimated media data: ${bytes.toLocaleString()} bytes.`;
  get('metadata-preview').textContent = get('write-capture-date').checked
    ? 'Add missing EXIF/XMP capture dates to new JPEG copies only, when a date is available.'
    : 'Preserve metadata as-is.';
  get('space-warning').textContent = bytes > plan.available_bytes
    ? 'Not enough free space for the estimated media data.'
    : 'Media estimate fits. Existing copies, metadata changes and filesystem overhead are not accounted for.';
}
