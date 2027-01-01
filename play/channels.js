const screenBox = document.querySelector('#screen');
const guide = document.querySelector('#guide');
const dial = document.querySelector('#dial');
const power = document.querySelector('#power');
const link = document.querySelector('#open');
const channels = [null, ...guide.querySelectorAll('li a')];
const noise = screenBox.querySelector('canvas');
const context = noise.getContext('2d');
let channel = 0;
let powered = true;
let animation;

function staticBurst() {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const start = performance.now();
  const image = context.createImageData(noise.width, noise.height);
  const pixels = new Uint32Array(image.data.buffer);
  noise.hidden = false;
  function draw() {
    const progress = (performance.now() - start) / 250;
    if (progress >= 1) {
      noise.hidden = true;
      return;
    }
    for (let i = 0; i < pixels.length; i++) {
      pixels[i] = 0xff000000 | Math.floor(Math.random() * 196) * 0x010101;
    }
    context.putImageData(image, 0, 0);
    noise.style.opacity = 1 - progress ** 3;
    animation = requestAnimationFrame(draw);
  }
  draw();
}

function tune(index) {
  channel = (index + channels.length) % channels.length;
  const entry = channels[channel];
  const title = entry?.querySelector('span').textContent ?? 'Channel guide';
  cancelAnimationFrame(animation);
  noise.hidden = true;
  screenBox.querySelector('iframe')?.remove();
  guide.hidden = !powered || !!entry;
  document.querySelector('output').value = powered ? `CH ${String(channel).padStart(2, '0')}` : '';
  dial.style.setProperty('--angle', `${-45 + channel * 45}deg`);
  document.title = `Struo Play · ${title}`;
  link.href = entry?.href ?? 'https://struo.run';
  link.textContent = entry ? `Open ${title} ↗` : 'struo.run ↗';
  if (!powered) return;
  staticBurst();
  if (!entry) return;

  const frame = document.createElement('iframe');
  frame.title = title;
  frame.src = entry.dataset.screen;
  if (entry.dataset.screen === '/player') {
    frame.onload = () => {
      const style = document.createElement('style');
      style.textContent = `
        .player article {width:100vw}
        .player .tv {padding:0;border:none;background:none;box-shadow:none}
        .player .glass {border-radius:0;box-shadow:none}
        .player .panel {padding:4px 9% 7px}
        .player #power {display:none}
      `;
      frame.contentDocument.head.append(style);
      frame.contentWindow.addEventListener('keydown', shortcuts);
    };
  }
  screenBox.append(frame);
}

function shortcuts(event) {
  if (!powered || event.altKey || event.metaKey || event.ctrlKey || event.defaultPrevented) return;
  if (event.key === 'ArrowRight') tune(channel + 1);
  else if (event.key === 'ArrowLeft') tune(channel - 1);
  else if (event.key === 'Escape' && channel) tune(0);
  else return;
  event.preventDefault();
}

guide.querySelectorAll('li a').forEach((entry, index) => {
  entry.onclick = event => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    tune(index + 1);
    document.querySelector('#home').focus({preventScroll: true});
  };
});
dial.onclick = document.querySelector('#next').onclick = () => tune(channel + 1);
document.querySelector('#prev').onclick = () => tune(channel - 1);
document.querySelector('#home').onclick = () => tune(0);
power.onclick = () => {
  powered = !powered;
  power.setAttribute('aria-pressed', String(powered));
  document.querySelectorAll('button:not(#power)').forEach(button => button.disabled = !powered);
  tune(channel);
};
window.addEventListener('keydown', shortcuts);
