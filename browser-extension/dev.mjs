import {getRelease, onTurnChange, releaseId} from './turn.mjs';

const status = document.createElement('div');
status.setAttribute('role', 'status');
status.className = 'bad';
const row = document.createElement('div');
row.hidden = true;
Object.assign(row.style, {
  display:'grid', gridTemplateColumns:'repeat(2, minmax(0, 1fr))', gap:'8px', marginTop:'12px',
});

// These Chinese controls are for Dev testing only and stay out of the shared locales.
const buttons = ['用 Dev 版', '用正式版'].map((label, index) => {
  const button = document.createElement('button');
  button.className = 'text';
  button.textContent = label;
  button.onclick = () => switchRelease(index === 1);
  return button;
});
row.append(...buttons);
// The switch remains reachable while the all-sites question hides the usual controls.
document.getElementById('usual').after(status, row);

let displayedRelease;
let switching = false;

async function refresh() {
  const release = await getRelease();
  displayedRelease = release?.enabled;
  row.hidden = !release;
  buttons.forEach((button, index) => {
    const pressed = displayedRelease === (index === 1);
    button.classList.toggle('main', pressed);
    button.setAttribute('aria-pressed', String(pressed));
  });
}

async function switchRelease(enabled) {
  if (switching || row.hidden || displayedRelease === enabled) return;
  switching = true;
  for (const button of buttons) button.disabled = true;
  status.textContent = '';
  try {
    await chrome.management.setEnabled(releaseId, enabled);
  } catch {
    status.textContent = '没能切换';
  } finally {
    await refresh();
    for (const button of buttons) button.disabled = false;
    switching = false;
  }
}

await onTurnChange(refresh);
