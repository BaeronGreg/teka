// The ready-made themes: a press shows the window in that theme and colours the band around it.
const band = document.getElementById('themes'), pick = document.getElementById('pick'), shot = band.querySelector('.win');
pick.addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  for (const x of pick.children) x.setAttribute('aria-pressed', x === b);
  band.style.setProperty('--g', b.dataset.g);
  band.style.setProperty('--t', b.dataset.t);
  const now = /theme-[a-z-]+?(?=-\d+\.webp)/g, to = 'theme-' + b.dataset.k;
  shot.srcset = shot.srcset.replace(now, to);
  shot.src = shot.src.replace(now, to);
});
// The film plays once by itself when it is in view, unless less motion is asked for; one button in place of the browser's bar.
const film = document.getElementById('film'), play = document.getElementById('play');
const say = () => { play.textContent = film.paused ? (film.ended ? play.dataset.again : play.dataset.play) : play.dataset.pause; };
const turn = () => film.paused ? film.play().catch(() => {}) : film.pause();
film.controls = false;
play.hidden = false;
play.addEventListener('click', turn);
film.addEventListener('click', turn);
for (const e of ['play', 'pause', 'ended']) film.addEventListener(e, say);
if (!matchMedia('(prefers-reduced-motion: reduce)').matches) {
  const eye = new IntersectionObserver(([e]) => {
    if (e.isIntersecting) { eye.disconnect(); if (film.paused) turn(); }
  }, { threshold: .6 });
  eye.observe(film);
}
