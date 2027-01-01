if (window === window.top) {
  const style = document.createElement('link');
  style.rel = 'stylesheet';
  style.href = '/playground.css';
  document.head.append(style);

  const nav = document.createElement('nav');
  nav.id = 'play-nav';
  nav.setAttribute('aria-label', 'Struo Play');
  nav.innerHTML = `
    <a href="https://struo.run"><img src="/struo-mark.webp" width="26" height="26" alt="">struo</a>
    <a href="https://struo.run/docs">Docs</a>
    <a href="https://github.com/tuist/struo">GitHub</a>
    <a href="/">← All playgrounds</a>`;
  document.body.prepend(nav);
  document.body.dataset.playground = location.pathname.split('/')[1].replace(/\.html$/, '');
}
