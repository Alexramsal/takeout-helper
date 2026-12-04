#!/usr/bin/env python3
"""Check workflow action placement in the Linux WebKitGTK engine (requires a display)."""
import json
from pathlib import Path

import gi

gi.require_version('Gtk', '3.0')
gi.require_version('WebKit2', '4.1')
from gi.repository import GLib, Gtk, WebKit2

window = Gtk.OffscreenWindow()
window.set_default_size(1000, 760)
content = WebKit2.UserContentManager()
content.add_script(WebKit2.UserScript.new(
    'window.__TAURI__ = {dialog: {}, core: {}};',
    WebKit2.UserContentInjectedFrames.TOP_FRAME,
    WebKit2.UserScriptInjectionTime.START, None, None))
view = WebKit2.WebView(user_content_manager=content)
window.add(view)
window.show_all()

probe = '''
const el = id => document.getElementById(id);
for (const id of ['archive-parts', 'years']) {
  for (let i = 1; i <= 22; i++) {
    const item = document.createElement(id === 'archive-parts' ? 'li' : 'p');
    item.textContent = `Takeout fixture ${i}`;
    el(id).append(item);
  }
}
el('archive-review').hidden = false;
el('archive-review').open = true;
el('archive-estimate').hidden = false;
el('archive-space').textContent = 'Extraction needs space on the destination disk.';
const check = (button, control, label) => {
  scrollTo(0, 0);
  const failures = [];
  const bounds = () => el(button).getBoundingClientRect();
  const visible = () => bounds().top >= 0 && bounds().bottom <= innerHeight;
  if (!visible()) failures.push(`${label}: action starts below the viewport`);
  el(control).scrollIntoView({block: 'end'});
  if (el(control).getBoundingClientRect().bottom > bounds().top)
    failures.push(`${label}: action obscures the preceding control`);
  if (!visible()) failures.push(`${label}: action disappears when scrolling`);
  if (document.scrollingElement.scrollWidth > innerWidth)
    failures.push(`${label}: horizontal overflow`);
  return failures;
};
const failures = check('analyze', 'destination', 'Prepare');
setStep('review');
const issues = [...failures, ...check('copy-and-verify', 'layout', 'Review')];
JSON.stringify({viewport: [innerWidth, innerHeight], issues});
'''
result = None


def finished(webview, task):
    global result
    try:
        result = json.loads(webview.evaluate_javascript_finish(task).to_string())
    finally:
        Gtk.main_quit()


def loaded(webview, event):
    if event == WebKit2.LoadEvent.FINISHED:
        webview.evaluate_javascript(
            "const style = document.createElement('style'); style.textContent = '* { animation: none !important }'; document.head.append(style);\n" + probe,
            -1, None, None, None, finished)


view.connect('load-changed', loaded)
view.load_uri((Path(__file__).resolve().parents[1] / 'ui/index.html').as_uri())
GLib.timeout_add_seconds(8, lambda: (Gtk.main_quit(), False)[1])
Gtk.main()
assert result is not None, 'No WebKitGTK result'
assert result['viewport'] == [1000, 760], result
assert not result['issues'], '\n'.join(result['issues'])
print('Prepare and Review actions visible at 1000 × 760')
