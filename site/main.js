// 首屏的「边界」：鼠标推过去，分界线先被顶弯，再用点力，光标就到另一台。
// 没有脚本、系统设了「减少动态效果」，或窗口窄到只剩手机首屏时，
// 停在 HTML / CSS 画好的静止画面，内容不受影响。
(() => {
  'use strict';

  const still = matchMedia('(prefers-reduced-motion: reduce)');
  const small = matchMedia('(max-width: 639.98px)'); // 和 style.css 的手机首屏同一条界
  const calm = () => still.matches || small.matches;

  // 点下载：浏览器照常下载，页面同时翻到那台电脑的安装说明。
  for (const link of document.querySelectorAll('a[data-then]')) {
    link.addEventListener('click', () => {
      document.getElementById(link.dataset.then)?.scrollIntoView({
        behavior: still.matches ? 'auto' : 'smooth',
        block: 'start',
      });
    });
  }

  const hero = document.querySelector('.hero');
  const seam = hero.querySelector('.seam');
  const curve = seam.querySelector('path');
  const arrow = hero.querySelector('.arrow');
  const hint = hero.querySelector('.hint');

  const BODY = 58; // 光标本身的宽度：它的右边碰到分界线就开始顶
  const LIFT = 72; // 手指会挡住光标，触屏时把光标画在手指上方
  const HALF = 88; // 鼓包的半高

  let side = 'L'; // 光标现在在哪台
  let point = null; // 正在推的指针（视口坐标）；null 表示没人在推
  let bulge = null; // 分界线被顶出去多远，左负右正
  let speed = 0;
  let middle = 0; // 鼓包中心的高度
  let x = 0;
  let y = 0; // 光标位置
  let hold = 0; // 0..1：光标贴住指针的程度，刚进来时从原位飞过去
  let last = 0;
  let raf = 0;

  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

  // 尺寸只在首次用到和窗口变化时量一次；停靠位置以样式表里的为准。
  let size = null;
  function measure() {
    if (size) return size;
    const { width, height } = hero.getBoundingClientRect();
    size = {
      mid: width / 2,
      restY: parseFloat(getComputedStyle(seam).top),
      restBulge: Math.min(118, width * 0.3),
      limit: Math.min(170, width * 0.36),
      top: HALF * 2,
      bottom: height - HALF * 1.9,
    };
    return size;
  }

  // 没人推时光标停在哪：贴着鼓包的内侧（或刚过去的那一侧）。
  const restX = (g) => g.mid + (side === 'L' ? bulge - 70 : bulge + 14);

  function begin() {
    if (bulge !== null) return;
    const g = measure();
    bulge = g.restBulge;
    middle = g.restY;
    x = restX(g);
    y = middle - 36;
    hero.classList.add('live');
  }

  function cross() {
    side = side === 'L' ? 'R' : 'L';
    hero.dataset.side = side;
  }

  function paint(g) {
    const start = bulge < 0 ? 2 : -2; // 多盖 2 像素，免得分界线上露出细缝
    const a = bulge.toFixed(2);
    curve.setAttribute(
      'd',
      `M${start} ${-2 * HALF}C0 ${-0.84 * HALF} ${a} ${-1.05 * HALF} ${a} 0` +
        `C${a} ${1.05 * HALF} 0 ${0.84 * HALF} ${start} ${2 * HALF}Z`,
    );
    curve.setAttribute('fill', bulge < 0 ? '#fff' : '#000');
    seam.style.transform = `translateY(${(middle - g.restY).toFixed(2)}px)`;
    arrow.style.transform = `translate(${(x - g.mid).toFixed(2)}px, ${(y - g.restY).toFixed(2)}px)`;
  }

  function frame(now) {
    raf = 0;
    const dt = Math.min(0.034, last ? (now - last) / 1000 : 0.016);
    last = now;
    const g = measure();
    const box = hero.getBoundingClientRect();

    // 页面滚走了、指针已经不在首屏上：当作松手。
    if (point && point.y > box.bottom) release();

    let goal = side === 'L' ? g.restBulge : -g.restBulge;
    let wantMiddle = g.restY;
    let pushing = false;
    if (point) {
      const px = point.x - box.left;
      const py = point.y - box.top - point.lift;
      const over = side === 'L' ? px + BODY - g.mid : g.mid - (px - 10);
      goal = 0;
      wantMiddle = py + 36;
      if (over > g.limit) cross();
      else if (over > 0) {
        goal = side === 'L' ? over : -over;
        pushing = true;
      }
    }

    // 弹簧按真实时间推进，60 Hz 和 120 Hz 屏幕上手感一样。
    const stiff = pushing ? 1224 : 468;
    const damp = pushing ? 42 : 10.5;
    for (let left = dt; left > 0; left -= 1 / 240) {
      const step = Math.min(left, 1 / 240);
      speed += ((goal - bulge) * stiff - speed * damp) * step;
      bulge += speed * step;
    }
    const target = clamp(wantMiddle, g.top, Math.max(g.top, g.bottom));
    middle += (target - middle) * (1 - Math.exp(-dt * (point ? 30 : 8)));

    let wantX = restX(g);
    let wantY = middle - 36;
    let follow = 1 - Math.exp(-dt * 14);
    if (point) {
      wantX = point.x - box.left;
      wantY = point.y - box.top - point.lift;
      hold = Math.min(1, hold + dt / 0.16);
      follow = Math.max(follow, hold);
    }
    x += (wantX - x) * follow;
    y += (wantY - y) * follow;
    paint(g);

    // 都停稳了就不再画，页面放着不动时不占处理器。
    const moving =
      Math.abs(goal - bulge) > 0.1 ||
      Math.abs(speed) > 1 ||
      Math.abs(target - middle) > 0.1 ||
      Math.abs(wantX - x) > 0.1 ||
      Math.abs(wantY - y) > 0.1;
    if (moving || demo) wake();
    else last = 0;
  }

  function wake() {
    if (!raf) raf = requestAnimationFrame(frame);
  }

  function release() {
    point = null;
    hold = 0;
    hero.classList.remove('held', 'on-link');
  }

  function track(e) {
    if (calm()) return;
    demo = null;
    begin();
    const lift = e.pointerType === 'mouse' ? 0 : LIFT;
    point = { x: e.clientX, y: e.clientY, lift };
    hero.classList.toggle('held', !lift);
    hero.classList.toggle('on-link', !!e.target.closest('a, button'));
    wake();
  }

  function letGo() {
    if (!point) return;
    release();
    wake();
  }

  hero.addEventListener('pointermove', (e) => {
    if (e.pointerType === 'mouse' || point) track(e);
  });
  hero.addEventListener('pointerdown', (e) => {
    if (e.pointerType !== 'mouse' && !e.target.closest('a, button')) track(e);
  });
  hero.addEventListener('pointerleave', letGo);
  hero.addEventListener('pointercancel', letGo);
  hero.addEventListener('pointerup', (e) => {
    if (e.pointerType !== 'mouse') letGo();
  });
  addEventListener('scroll', () => point && wake(), { passive: true });
  addEventListener('resize', () => {
    size = null;
    if (bulge !== null) wake();
  });

  // 键盘（或点一下提示文字）也能看它过去：替你推一次。
  let demo = null;
  hint.addEventListener('click', (e) => {
    if (calm() || (point && e.detail > 0)) return; // 鼠标点的，自己已经推过来了
    begin();
    const g = measure();
    const from = { x, y };
    const to = g.mid + (side === 'L' ? g.limit + 40 : -g.limit - 90);
    demo = { began: performance.now() };
    const run = demo;
    const push = (now) => {
      if (demo !== run) return;
      const t = clamp((now - run.began) / 900, 0, 1);
      const ease = t * t * (3 - 2 * t);
      const box = hero.getBoundingClientRect();
      point = { x: box.left + from.x + (to - from.x) * ease, y: box.top + from.y, lift: 0 };
      wake();
      if (t < 1) requestAnimationFrame(push);
      else {
        demo = null;
        letGo();
      }
    };
    requestAnimationFrame(push);
  });

  const flat = curve.getAttribute('d');
  const offer = () => {
    hint.hidden = calm();
    if (!calm() || bulge === null) return;
    // 中途打开「减少动态效果」，或把窗口拖窄：回到样式表画好的静止画面。
    cancelAnimationFrame(raf);
    raf = last = speed = 0;
    demo = bulge = null;
    release();
    side = hero.dataset.side = 'L';
    hero.classList.remove('live');
    curve.setAttribute('d', flat);
    curve.removeAttribute('fill');
    seam.style.transform = arrow.style.transform = '';
  };
  still.addEventListener('change', offer);
  small.addEventListener('change', offer);
  offer();
})();
