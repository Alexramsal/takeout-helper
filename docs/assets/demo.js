'use strict';

const demo = document.querySelector('[data-demo]');
if (demo) {
  const sections = [...demo.querySelectorAll('[data-step]')];
  const steps = [...demo.querySelectorAll('[data-indicator]')];
  const layout = demo.querySelector('select');
  const path = demo.querySelector('code[data-path]');
  const confirm = demo.querySelector('[data-confirm]');
  const show = (step) => {
    sections.forEach(section => { section.hidden = section.dataset.step !== step; });
    steps.forEach(indicator => {
      if (indicator.dataset.indicator === step) indicator.setAttribute('aria-current', 'step');
      else indicator.removeAttribute('aria-current');
    });
    demo.querySelector('[data-step="' + step + '"] h2').focus({preventScroll:true});
  };
  const displayPath = () => { path.textContent = layout.selectedOptions[0].dataset.path; };
  layout.addEventListener('change', displayPath);
  demo.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (!button) return;
    if (button.hasAttribute('data-ask')) {
      confirm.hidden = false;
      button.setAttribute('aria-expanded', 'true');
      confirm.querySelector('button').focus();
    }
    if (button.hasAttribute('data-cancel')) {
      confirm.hidden = true;
      const ask = demo.querySelector('[data-ask]');
      ask.setAttribute('aria-expanded', 'false');
      ask.focus();
    }
    if (button.dataset.next) {
      confirm.hidden = true;
      demo.querySelector('[data-ask]').setAttribute('aria-expanded', 'false');
      if (button.hasAttribute('data-reset')) { layout.selectedIndex = 0; displayPath(); }
      show(button.dataset.next);
    }
  });
  demo.querySelectorAll('button[data-enhance]').forEach(button => { button.hidden = false; });
  displayPath();
}
