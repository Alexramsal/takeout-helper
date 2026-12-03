'use strict';
const { dialog, core } = window.__TAURI__;
const get = id => document.getElementById(id);
const folders = { source: null, destination: null };
const controls = document.querySelectorAll('#planner button');
let busy = false;
let cancellation;
let previewToken;
let cancelPrompt = false;
let currentPlan;
let paused = false;
let pauseRequest;
let archives = [];
let archiveEstimate;

const executionEvents = [];
function recordExecution(phase, detail = '') {
  if (executionEvents.length === 200) executionEvents.shift();
  executionEvents.push({ at: new Date().toISOString(), phase, detail: String(detail).slice(0, 480) });
}
function showError(phase, error) {
  recordExecution(phase, error);
  get('error').textContent = String(error);
}

get('execution-log').addEventListener('click', async () => {
  if (busy) return;
  busy = true;
  updateControls();
  try {
    const path = await core.invoke('export_execution_log', { events: executionEvents });
    if (path) get('execution-log-status').textContent = `Execution log saved: ${path}`;
  } catch (error) {
    showError('log_export_error', error);
  } finally {
    busy = false;
    updateControls();
    get('execution-log').focus();
  }
});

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
  get('planner').hidden = step !== 'prepare';
  get('results').hidden = step !== 'review';
  get('review-actions').hidden = step === 'prepare';
  get('back-to-prepare').hidden = step !== 'review';
  get('copy-and-verify').hidden = step !== 'review';
  for (const name of ['prepare', 'review', 'export']) {
    const item = get(`${name}-step`);
    if (name === step) item.setAttribute('aria-current', 'step');
    else item.removeAttribute('aria-current');
  }
}

get('back-to-prepare').addEventListener('click', async () => {
  if (busy) return;
  busy = true;
  updateControls();
  try {
    if (archives.length && folders.source) {
      if (!await dialog.confirm('Discard the temporary files? Original ZIPs and any published library files stay unchanged. A new review requires extracting again.', { title: 'Discard ZIP preview?' })) return;
      try {
        await core.invoke('discard_import');
        recordExecution('workspace_discarded');
      } finally {
        folders.source = null;
        currentPlan = null;
        setPaused(false);
        setStep('prepare');
      }
    }
    setStep('prepare');
    get('status').textContent = '';
    get('error').textContent = '';
  } catch (error) {
    showError('discard_error', error);
  } finally {
    busy = false;
    updateControls();
    get(currentPlan && !get('results').hidden ? 'back-to-prepare' : 'choose-archives').focus();
  }
});

function exportProgress(id, title, state, done, total) {
  const bar = get(`${id}-track`);
  get(`${id}-phase`).textContent = `${title} · ${state}`;
  if (total === undefined) bar.removeAttribute('value');
  else {
    bar.max = Math.max(total, 1);
    bar.value = done;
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

function formatArchiveBytes(bytes) {
  return `${bytes.toLocaleString('en-US')} bytes`;
}

function renderArchiveReview() {
  get('archive-review').hidden = !archiveEstimate;
  get('archive-estimate').hidden = !archiveEstimate;
  if (!archiveEstimate) return;
  const list = get('archive-parts');
  list.replaceChildren();
  for (const { name, bytes } of archiveEstimate.parts) {
    const item = document.createElement('li');
    item.textContent = `${name} · ${formatArchiveBytes(bytes)}`;
    list.append(item);
  }
  // Numbering is a hint, not proof that the selected set is complete.
  const partPattern = /^(.*-)(\d{3,})(?:\s*\(\d+\))?\.zip$/i;
  const first = archiveEstimate.parts[0]?.name.match(partPattern);
  const numbers = first ? archiveEstimate.parts.map(({ name }) => {
    const m = name.match(partPattern);
    return m?.[1] === first[1] ? Number(m[2]) : NaN;
  }).sort((a, b) => a - b) : [];
  const gap = numbers.length && numbers.every(Number.isSafeInteger)
    && numbers.some((number, index) => number > (index ? numbers[index - 1] + 1 : 1));
  get('archive-warning').textContent = gap ? 'An archive part may be missing. Check your original download.' : '';
  get('archive-space').textContent = `Extraction needs about ${formatArchiveBytes(archiveEstimate.bytes)} on the destination disk. Free space is checked before unpacking.`;
}

get('choose-archives').addEventListener('click', async () => {
  if (busy) return;
  busy = true;
  updateControls();
  get('error').textContent = '';
  try {
    const picked = await dialog.open({ directory: false, multiple: true, title: 'Choose Takeout ZIP files', filters: [{ name: 'ZIP archives', extensions: ['zip'] }] });
    if (!Array.isArray(picked) || !picked.length) return;
    const paths = [...new Set(picked)];
    archives = [];
    archiveEstimate = undefined;
    renderArchiveReview();
    folders.source = null;
    get('source-path').textContent = 'No source selected';
    get('results').hidden = true;
    currentPlan = null;
    hideVerifiedResults();
    setPaused(false);
    setStep('prepare');
    recordExecution('zip_preflight', `${paths.length} selected`);
    get('status').textContent = 'Checking the selected ZIP files…';
    archiveEstimate = await core.invoke('inspect_archives', { archives: paths });
    archives = paths;
    get('source-path').textContent = `${paths.length} ZIP ${paths.length === 1 ? 'file' : 'files'} selected`;
    renderArchiveReview();
    get('status').textContent = 'Review the archive parts and select a library destination.';
  } catch (error) {
    get('status').textContent = '';
    showError('zip_preflight_error', error);
  } finally {
    busy = false;
    updateControls();
    get('choose-archives').focus();
  }
});

function updateControls() {
  get('ambient-background').setAttribute('data-state', busy ? 'busy' : currentPlan ? 'review' : 'idle');
  for (const control of controls) control.disabled = busy;
  get('back-to-prepare').disabled = busy;
  get('execution-log').disabled = busy || executionEvents.length === 0;
  get('open-destination').disabled = busy;
  get('export-report').disabled = busy;
  get('analyze').textContent = archives.length ? 'Extract and analyze' : 'Analyze folders';
  get('analyze').disabled = busy || (!folders.source && !archives.length) || !folders.destination;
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
      if (kind === 'source') {
        archives = [];
        archiveEstimate = undefined;
        renderArchiveReview();
      }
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

get('cancel').addEventListener('click', async () => {
  const token = previewToken;
  if (!token || cancellation || cancelPrompt || get('cancel').disabled) return;
  cancelPrompt = true;
  get('cancel').disabled = true;
  const importing = archives.length > 0;
  try {
    const confirmed = await dialog.confirm(importing
      ? 'Stop this import and remove its temporary files? The original ZIP files will not change. You will need to start extraction again.'
      : 'Stop this analysis? The original files will not change.',
      { title: importing ? 'Cancel import?' : 'Cancel analysis?' });
    if (!confirmed || previewToken !== token) return;
    get('status').textContent = importing ? 'Stopping import. Waiting for temporary files to be removed…' : 'Cancelling analysis…';
    recordExecution('cancel_requested');
    cancellation = core.invoke('cancel_preview');
    if (!(await cancellation) && previewToken === token) {
      cancellation = null;
      get('status').textContent = 'The operation is already finishing.';
    }
  } catch (error) {
    if (previewToken === token) {
      cancellation = null;
      showError('cancel_error', `Cannot cancel: ${error}`);
    }
  } finally {
    cancelPrompt = false;
    if (previewToken === token && !cancellation) get('cancel').disabled = false;
  }
});

get('planner').addEventListener('submit', async event => {
  event.preventDefault();
  if (get('analyze').disabled) return;
  busy = true;
  updateControls();
  get('results').hidden = true;
  currentPlan = null;
  hideVerifiedResults();
  setPaused(false);
  get('error').textContent = '';
  setStep('prepare');
  get('planner').hidden = true;
  get('status').textContent = archives.length ? 'Checking the selected ZIP files…' : 'Analyzing folders. No files are being written.';
  get('scan').hidden = Boolean(archives.length);
  previewToken = {};
  get('cancel').hidden = false;
  const bar = get('scan-progress');
  const progress = new core.Channel();
  let receiving = true;
  let lastPhase;
  progress.onmessage = ({ phase, done, total, files_done, files_total, part, folder, working_folder }) => {
    if (!receiving || cancellation) return;
    if (phase !== lastPhase) { recordExecution(phase); lastPhase = phase; }
    if (!cancelPrompt && get('cancel').disabled) {
      get('cancel').disabled = false;
      get('cancel').focus();
    }
    if (phase === 'checking_archives') {
      get('cancel').textContent = 'Cancel import';
      return;
    }
    if (phase === 'extracting') {
      get('extract-progress').hidden = false;
      get('cancel').textContent = 'Cancel extraction';
      const extraction = get('extract-bar');
      extraction.max = Math.max(total || files_total, 1);
      extraction.value = total ? done : files_done;
      const percent = Math.floor(100 * extraction.value / extraction.max);
      get('extract-label').textContent = `${percent}% · ${files_done} of ${files_total} entries · ${done.toLocaleString()} of ${total.toLocaleString()} bytes`;
      get('extract-current').textContent = `ZIP: ${part} · Working subfolder: ${folder}`;
      get('extract-location').textContent = `Temporary folder: ${working_folder}. Library destination stays unchanged: ${folders.destination}.`;
      if (!get('status').textContent.startsWith('Extracting')) {
        get('status').textContent = 'Extracting to temporary storage. Your ZIP files stay unchanged.';
      }
      return;
    }
    get('extract-progress').hidden = true;
    get('scan').hidden = false;
    get('cancel').textContent = 'Cancel analysis';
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
    const usingArchives = Boolean(archives.length);
    if (usingArchives && !await dialog.confirm(
      `Extract ${archives.length} ZIP files to a temporary folder beside ${folders.destination}? The ZIP files and library stay unchanged until you confirm export.`,
      { title: 'Extract ZIP files?' })) {
      get('status').textContent = 'Extraction not started.';
      return;
    }
    recordExecution(usingArchives ? 'import_started' : 'analysis_started');
    const response = usingArchives
      ? await core.invoke('preview_archives', { archives, output: folders.destination, progress })
      : await core.invoke('preview', { input: folders.source, output: folders.destination, progress });
    if (response === null) {
      recordExecution('cancelled');
      get('status').textContent = usingArchives ? 'Import cancelled. Its temporary files were removed. You can extract the same ZIP files again.' : 'Analysis cancelled. You can analyze the same folders again.';
      return;
    }
    const plan = usingArchives ? response.plan : response;
    if (usingArchives) folders.source = response.source;
    get('summary-photos').textContent = plan.photos.toLocaleString('en');
    get('summary-videos').textContent = plan.videos.toLocaleString('en');
    get('summary-sidecars').textContent = plan.sidecars.toLocaleString('en');
    get('summary-duplicates').textContent = plan.duplicate_files.toLocaleString('en');
    get('metrics').textContent = `Analysis errors: ${plan.analysis_errors} (invalid or unreadable matched metadata)\n`
      + `Media data: ${plan.media_bytes.toLocaleString()} bytes · Free space: ${plan.available_bytes.toLocaleString()} bytes`;
    renderTimeline(plan.timeline, plan.undated);
    currentPlan = plan;
    recordExecution('plan_ready', `${plan.media} media; ${plan.analysis_errors} analysis errors`);
    renderExportPreview(plan);
    get('results').hidden = false;
    setStep('review');
    get('status').textContent = `Plan ready. Photos: ${plan.photos}. Videos: ${plan.videos}. Analysis errors: ${plan.analysis_errors}.`;
  } catch (error) {
    get('status').textContent = '';
    showError('analysis_error', error);
  } finally {
    receiving = false;
    previewToken = undefined;
    await cancellation?.catch(() => {});
    cancellation = null;
    busy = false;
    get('scan').hidden = true;
    get('extract-progress').hidden = true;
    get('cancel').hidden = true;
    get('cancel').disabled = true;
    updateControls();
    if (!currentPlan) setStep('prepare');
    get(currentPlan ? 'copy-and-verify' : 'analyze').focus();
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
  let lastPhase;
  progress.onmessage = ({ phase, done, total }) => {
    if (!receiving) return;
    if (phase !== lastPhase) { recordExecution(phase); lastPhase = phase; }
    if (phase === 'copying') {
      setStep('export');
      exportProgress('copy', 'Copy', total === undefined ? 'Preparing entries…' : `${done} of ${total} entries processed`, done, total);
      exportProgress('verify', 'Verify SHA-256', 'Pending', 0, 1);
      if (pauseButton.hidden) {
        get('status').textContent = 'Copying files and creating library folders as needed.';
        pauseButton.hidden = false;
        pauseButton.disabled = false;
        pauseButton.focus();
      }
    } else if (phase === 'verifying') {
      exportProgress('copy', 'Copy', 'Complete', 1, 1);
      exportProgress('verify', 'Verify SHA-256', total === undefined ? 'Preparing checks…' : `${done} of ${total} entries checked`, done, total);
      if (get('status').textContent !== 'Verifying library hashes…') get('status').textContent = 'Verifying library hashes…';
      pauseButton.hidden = true;
      pauseButton.disabled = true;
    } else {
      return;
    }
    bar.hidden = false;
    get('export-location').hidden = false;
    get('export-location').textContent = `Library destination: ${folders.destination}`;
  };
  try {
    const result = await core.invoke('copy_and_verify', {
      input: folders.source, output: folders.destination, layout: get('layout').value,
      writeCaptureDate: get('write-capture-date').checked, progress,
    });
    if (result?.paused) {
      recordExecution('export_paused');
      setStep('review');
      setPaused(true);
      get('status').textContent = 'Copy paused. Completed copies were kept. Resume and verify to continue.';
      return;
    }
    if (result !== null) {
      recordExecution('export_verified', `${result.verified} entries verified`);
      if (result.cleanup_warning) showError('cleanup_error', result.cleanup_warning);
      setStep('export');
      setPaused(false);
      get('copied-total').textContent = String(result.copied);
      get('reused-total').textContent = String(result.reused);
      get('verified-total').textContent = String(result.verified);
      get('verified-results').hidden = false;
    } else {
      recordExecution('export_declined');
      setStep('review');
    }
    get('status').textContent = result === null ? 'Export declined. No files were written.'
      : `Copied: ${result.copied}. Reused: ${result.reused}. Library entries verified: ${result.verified}.`;
  } catch (error) {
    get('status').textContent = '';
    showError('export_error', error);
  } finally {
    receiving = false;
    if (get('verified-results').hidden) setStep('review');
    bar.hidden = true;
    get('export-location').hidden = true;
    pauseButton.hidden = true;
    pauseButton.disabled = true;
    await pauseRequest;
    busy = false;
    updateControls();
    get(get('verified-results').hidden ? 'copy-and-verify' : 'open-destination').focus();
  }
});

setStep('prepare');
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
  get('space-warning').textContent = archives.length
    ? 'Unchanged media can be linked from temporary storage. Filesystem fallback and metadata edits may need extra space.'
    : bytes > plan.available_bytes
    ? 'Not enough free space for the estimated media data.'
    : 'Media estimate fits. Existing copies, metadata changes and filesystem overhead are not accounted for.';
}
