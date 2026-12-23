import { createCosmic, row, col, solveLayout, tokenize } from './cosmic.js';

const styles = getComputedStyle(document.documentElement);
const color = name => styles.getPropertyValue('--' + name).trim();

// The DOM owns the links, numeric labels and input targets. The canvas only
// supplies their shared graphic, so text zoom and keyboard navigation work.
function diagram(container, draw) {
  const canvas = document.createElement('canvas');
  if (!canvas.getContext('2d')) return;
  canvas.setAttribute('aria-hidden', 'true');
  container.append(canvas);
  container.classList.add('is-drawn');
  let dirty = true;
  const scene = createCosmic(canvas, {
    onResize() { dirty = true; },
    idle: () => true,
    settleFrames: 1,
    render(ctx, {w, h}) {
      if (!dirty) return;
      dirty = false;
      ctx.clearRect(0, 0, w, h);
      if (w && h) draw(ctx, w, h);
    },
  });
  new ResizeObserver(scene.resize).observe(container);
  document.fonts.ready.then(scene.resize);
  function invalidate() {
    dirty = true;
    scene.wake('state');
  }
  for (const type of ['pointerover', 'pointerleave', 'focusin', 'focusout']) {
    container.addEventListener(type, invalidate);
  }
  return invalidate;
}

// Build a tiny isometric page from the actual program or source lines.
// Stippled edges and glyphs are cached. Only the dust in flight gets drawn
// particle by particle while a page is visible.
function sourcePage(source) {
  const page = document.createElement('canvas');
  page.width = 432;
  page.height = 168;
  const ctx = page.getContext('2d');
  ctx.scale(2, 2);
  ctx.translate(108, 42);
  let seed = 31;
  for (const ch of source) seed = (Math.imul(31, seed) + ch.charCodeAt(0)) >>> 0;
  const rand = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296);
  const points = [[-90,0],[-22,-30],[90,0],[22,30]];
  ctx.beginPath();
  for (const p of points) ctx.lineTo(...p);
  ctx.closePath();
  ctx.fillStyle = 'rgba(20,12,3,.93)';
  ctx.fill();
  ctx.strokeStyle = 'rgba(255,159,32,.68)';
  ctx.lineWidth = .75;
  ctx.stroke();
  for (let i = 0; i < 4; i++) {
    const a = points[i], b = points[(i+1)%4];
    ctx.fillStyle = i < 2 ? '#ffb046' : '#ffcd70';
    for (let k = 0; k < 450; k++) {
      const u = rand();
      const blur = rand()**5 * 11;
      const x = a[0] + u*(b[0]-a[0]) + (rand()-.5)*blur;
      const y = a[1] + u*(b[1]-a[1]) + (rand()-.5)*(blur+1);
      ctx.globalAlpha = rand()*.84;
      ctx.fillRect(x,y,rand()+.35,1);
    }
  }
  const lines = source.trim().split('\n');
  for (let row = 0; row < 11; row++) {
    const line = lines[row%lines.length], v = .1 + row*.078;
    const left = .12 + Math.min(.24, (line.length-line.trimStart().length)*.02);
    for (let col = 0; col < Math.min(30,line.length); col++) {
      const u = left + col*.024;
      if (u > .92 || !line[col].trim()) continue;
      ctx.globalAlpha = .35+rand()*.6;
      ctx.fillStyle = col < 3 ? '#ffdd8d' : '#ffa72a';
      const x = -90+u*112+v*68, y = u*30-v*30;
      ctx.fillRect(x,y,1.95,1.1);
    }
  }
  const dust = Array.from({length:104}, () => {
    const u = rand(), v = rand()*.38;
    return {x:-90+u*112+v*68, y:u*30-v*30, dx:30+rand()*120, dy:(rand()-.55)*76,
      delay:rand(), speed:.12+rand()*.24, size:rand()>.87 ? 1.8 : 1};
  });
  return {page,dust};
}

function archive(header, controls) {
  const canvas = document.createElement('canvas');
  if (!canvas.getContext('2d')) return;
  canvas.setAttribute('aria-hidden','true');
  const box = document.createElement('nav');
  box.className = 'ex-archive';
  const guide = header.classList.contains('ex-summary');
  box.setAttribute('aria-label', guide ? 'Preview source by step' : 'Open an example from each topic');
  const buttons = controls.map(item => {
    const link = document.createElement(guide ? 'button' : 'a');
    const label = document.createElement('span');
    const mark = document.createElement('span');
    mark.setAttribute('aria-hidden','true');
    mark.textContent = guide ? '+' : '→';
    if (guide) {
      link.type = 'button';
      link.addEventListener('click', () => item.open());
      link.setAttribute('aria-controls', 'ex-preview');
    } else {
      link.href = item.href;
    }
    label.textContent = item.label;
    link.setAttribute('aria-label', item.label + ' · ' + item.name);
    link.title = item.name;
    link.append(label, mark);
    box.append(link);
    return link;
  });
  box.append(canvas);
  header.append(box);
  header.classList.add('has-archive');
  const images = controls.map(item => sourcePage(item.source));
  const reduce = matchMedia('(prefers-reduced-motion: reduce), (forced-colors: active)');
  let inside = false, dirty = true, tick = 0, last = 0, current = -1, rows = [];
  const moving = () => inside && !document.hidden && !reduce.matches && document.documentElement.dataset.motion !== 'paused';
  const scene = createCosmic(canvas, {
    idle: () => !moving(),
    settleFrames: 1,
    onResize() { dirty = true; },
    render(ctx, {w,h,t}) {
      if (!inside || document.hidden || !w || !h) return;
      const play = moving();
      if (!dirty && (!play || t-last < 1/24)) return;
      if (play && last) tick += Math.min(.08, t-last);
      last = play ? t : 0;
      if (dirty) {
        rows = buttons.map(b => ({y:b.offsetTop+b.offsetHeight/2, x:b.firstChild.offsetLeft, dim:b.classList.contains('is-muted'),
          focus:b.matches(':hover,:focus-visible'), active:b.getAttribute('aria-expanded')==='true'}));
      }
      dirty = false;
      const focus = rows.findIndex(r => r.focus);
      const selected = focus < 0 ? current : focus;
      const edge = rows[0].x;
      const scale = Math.max(.1, Math.min((edge-24)/216, h/138, guide ? 1.02 : 1.18));
      const center = edge*.48;
      const gap = (h - 70*scale)/(images.length-1);
      ctx.clearRect(0,0,w,h);
      for (let i = images.length-1; i >= 0; i--) {
        const row = rows[i], item = images[i];
        const hot = i === selected;
        const x = center + scale*((hot ? 10 : 0) + 3*Math.sin(tick*.82+i*.75));
        const y = 35*scale + i*gap + 1.6*Math.sin(tick*1.5+i*.68);
        const tip = x + 90*scale;
        ctx.globalAlpha = hot || row.active ? 1 : .56;
        ctx.strokeStyle = hot ? '#ffd27b' : '#a77932';
        ctx.lineWidth = .85;
        ctx.beginPath();
        ctx.moveTo(tip,y);
        ctx.lineTo(tip+(edge-tip)*.6,row.y);
        ctx.lineTo(edge-9,row.y);
        ctx.stroke();
        ctx.fillStyle = '#ffb642';
        ctx.fillRect(edge-10,row.y-1.5,3,3);
        ctx.save();
        ctx.translate(x,y);
        ctx.scale(scale,scale);
        ctx.globalAlpha = hot ? 1 : row.dim ? .33 : selected < 0 ? .95 : .66;
        if (hot) {
          ctx.shadowColor = '#ff9200';
          ctx.shadowBlur = 8;
        }
        ctx.drawImage(item.page,-108,-42,216,84);
        ctx.shadowBlur = 0;
        ctx.fillStyle = hot ? '#ffe5a8' : '#ffab30';
        for (const p of item.dust) {
          const u = (p.delay+tick*p.speed)%1;
          const spread = (1-u)**2;
          ctx.globalAlpha = Math.min(u*2,1)*(hot ? .97 : .72);
          ctx.fillRect(p.x-p.dx*spread,p.y+p.dy*spread,p.size,p.size);
        }
        ctx.restore();
      }
      ctx.globalAlpha = 1;
    }
  });
  function invalidate() {
    dirty = true;
    if (inside && !document.hidden) scene.wake('file');
  }
  function refresh() {
    last = 0;
    invalidate();
  }
  new IntersectionObserver(([entry]) => {
    inside = entry.isIntersecting;
    refresh();
  }).observe(box);
  new ResizeObserver(scene.resize).observe(box);
  reduce.addEventListener('change',refresh);
  document.addEventListener('visibilitychange',refresh);
  document.addEventListener('motionchange',refresh);
  document.fonts.ready.then(invalidate);
  for (const name of ['pointerover','pointerleave','focusin','focusout']) box.addEventListener(name,invalidate);
  return (index, picks) => {
    current = index;
    buttons.forEach((button,i) => {
      if (guide) {
        button.setAttribute('aria-expanded', String(i===current));
        button.lastChild.textContent = i === current ? '−' : '+';
      } else if (picks) {
        const entry = picks[i];
        button.classList.toggle('is-muted', !entry);
        const label = entry ? entry.querySelector('h3').textContent : controls[i].label;
        const name = entry ? entry.querySelector('.ex-task').textContent : controls[i].name;
        button.href = entry ? entry.href : controls[i].href;
        button.firstChild.textContent = label;
        button.setAttribute('aria-label',label + ' · ' + name);
        button.title = name;
      }
      button.classList.toggle('is-current',i===current);
    });
    invalidate();
  };
}


// A segment represents a program, in the same order as the text list.
// The entire row still filters. On a precise pointer, selecting a segment
// also brings that particular result into view.
function library(view) {
  const filters = view.querySelector('.ex-options');
  const groups = Array.from(view.querySelectorAll('[data-topic]'), topic => ({
    button: filters.querySelector('[data-filter="' + topic.dataset.topic + '"]'),
    entries: Array.from(topic.querySelectorAll('.ex-entry')),
  }));
  const updateArchive = archive(document.querySelector('.ex-lead'), groups.map(group => {
    const first = group.entries[0];
    return {
      name:first.querySelector('.ex-task').textContent,
      href:first.href,
      label:first.querySelector('h3').textContent,
      source:group.entries.map(e => e.querySelector('h3').textContent).join('\n')
    };
  }));
  function syncArchive() {
    const index = groups.findIndex(g => g.button.getAttribute('aria-pressed') === 'true');
    updateArchive?.(index, groups.map(g => g.entries.find(e => !e.hidden)));
  }
  syncArchive();
  const capacity = Math.max(...groups.map(g => g.entries.length));
  const slots = row({gap:3}, Array.from({length:capacity}, (_, i) => ({id:i+1})));
  const hint = document.createElement('div');
  hint.className = 'ex-hint';
  hint.setAttribute('aria-hidden', 'true');
  filters.after(hint);
  let selected;
  function select(entry) {
    if (selected === entry) return;
    selected = entry;
    hint.replaceChildren();
    if (entry) {
      const name = document.createElement('code');
      name.textContent = entry.querySelector('h3').textContent;
      hint.append(name, entry.querySelector('.ex-task').textContent);
    }
    redraw();
  }
  const redraw = diagram(filters, ctx => {
    const all = filters.firstElementChild.getAttribute('aria-pressed') === 'true';
    for (const group of groups) {
      const {button, entries} = group;
      const active = button.getAttribute('aria-pressed') === 'true';
      const highlight = active || button.matches(':hover,:focus-visible');
      const pad = parseFloat(getComputedStyle(button).paddingLeft);
      const boxes = solveLayout(slots, {
        x:button.offsetLeft + pad, y:button.offsetTop + button.offsetHeight - 16,
        w:button.offsetWidth - 2 * pad, h:5,
      }).byId;
      group.hits = [];
      entries.forEach((entry, index) => {
        const {x,y,w,h} = boxes[index+1];
        const matched = entry.hasAttribute('data-match');
        const extra = selected === entry ? 3 : 0;
        ctx.fillStyle = !matched ? color('line') : extra ? color('ink') :
          highlight ? color('accent') : all ? color('orange') : '#948062';
        if (extra) {
          ctx.shadowBlur = 9;
          ctx.shadowColor = color('orange');
        }
        ctx.fillRect(Math.round(x), y-extra, Math.floor(w), h+2*extra);
        ctx.shadowBlur = 0;
        if (matched) group.hits.push({entry,x,y,w,h});
      });
    }
  });
  if (!redraw) return;
  function segment(group, event) {
    if (event.pointerType === 'touch' || !group.hits) return;
    const rect = filters.getBoundingClientRect();
    const left = event.clientX - rect.left, top = event.clientY - rect.top;
    return group.hits.find(({x,y,w,h}) =>
      left >= x && left <= x+w && top >= y-4 && top <= y+h+4
    )?.entry;
  }
  const entries = groups.flatMap(group => group.entries);
  for (const group of groups) {
    const {button} = group;
    button.addEventListener('pointermove', event => select(segment(group, event)));
    button.addEventListener('pointerleave', () => select());
    button.addEventListener('pointerdown', event => { group.pressed = segment(group, event); });
    button.addEventListener('click', event => {
      if (event.detail && group.pressed && !group.pressed.hidden) group.pressed.focus();
      group.pressed = null;
    });
    button.addEventListener('keydown', event => {
      if (event.key !== 'ArrowRight' || event.altKey || event.ctrlKey || event.metaKey) return;
      const first = group.entries.find(entry => entry.hasAttribute('data-match'));
      if (!first) return;
      event.preventDefault();
      if (first.hidden) button.click();
      first.focus();
    });
    for (const entry of group.entries) {
      entry.addEventListener('pointerenter', () => select(entry));
      entry.addEventListener('pointerleave', () => select());
      entry.addEventListener('focus', () => select(entry));
      entry.addEventListener('blur', () => select());
      entry.addEventListener('keydown', event => {
        if (event.altKey || event.ctrlKey || event.metaKey) return;
        const visible = entries.filter(item => !item.hidden);
        const index = visible.indexOf(entry);
        const dest = {ArrowUp:visible[index-1], ArrowDown:visible[index+1], ArrowLeft:button}[event.key];
        if (dest) {
          event.preventDefault();
          dest.focus();
        }
      });
    }
  }
  view.addEventListener('filterchange', () => { select(); syncArchive(); redraw(); });
}

// In wide layouts the selected step opens under the three columns. In a
// narrow layout the same panel follows the step, keeping its context visible.
function walkthrough(list) {
  const steps = Array.from(list.children);
  const buttons = steps.map(item => item.querySelector('.ex-peek'));
  if (buttons.some(b => !b)) return;
  const wrapper = document.createElement('div');
  wrapper.className = 'ex-track';
  list.before(wrapper);
  wrapper.append(list);
  const panel = document.createElement('section');
  panel.id = 'ex-preview';
  panel.hidden = true;
  panel.setAttribute('aria-label', 'Code for the selected step');
  const top = document.createElement('div');
  top.className = 'ex-file';
  const link = document.createElement('a');
  link.className = 'ex-source';
  const close = document.createElement('button');
  close.type = 'button';
  close.textContent = 'Close ×';
  const pre = document.createElement('pre');
  const code = document.createElement('code');
  pre.tabIndex = 0;
  pre.append(code);
  top.append(link, close);
  wrapper.after(panel);
  let current = -1;
  const updateArchive = archive(document.querySelector('.ex-summary'), steps.map((step,i) => ({
    label:step.querySelector('.ex-source').firstChild.textContent.trim(),
    name:'Preview code for ' + step.querySelector('h3').textContent,
    open:() => choose(current === i ? -1 : i, true),
    source:step.querySelector('template').content.textContent
  })));
  const narrow = matchMedia('(max-width: 820px)');
  function placePanel() {
    if (current < 0) return;
    if (narrow.matches) steps[current].append(panel);
    else wrapper.after(panel);
  }
  narrow.addEventListener('change', placePanel);
  const redraw = diagram(wrapper, (ctx, width, height) => {
    const vertical = narrow.matches;
    const gap = parseFloat(getComputedStyle(list).gap);
    const track = vertical
      ? col({gap}, steps.map((step, i) => ({id:i+1,h:step.getBoundingClientRect().height})))
      : row({gap}, steps.map((_, i) => ({id:i+1})));
    const nodes = solveLayout(track, {w:width,h:height}).byId;
    const hover = steps.findIndex(el => el.matches(':hover,:focus-within'));
    for (let i = 0; i < steps.length - 1; i++) {
      const from = nodes[i+1], to = nodes[i+2];
      const active = hover === i || hover === i+1 || current > i;
      const run = vertical ? to.y - from.y - 51 : to.x - from.x - 56;
      ctx.save();
      ctx.translate(vertical ? 15.5 : from.x + 44, vertical ? from.y + 39 : 16.5);
      if (vertical) ctx.rotate(Math.PI / 2);
      ctx.beginPath();
      ctx.moveTo(0,0);
      ctx.lineTo(run,0);
      ctx.moveTo(run-6,-5);
      ctx.lineTo(run,0);
      ctx.lineTo(run-6,5);
      ctx.lineWidth = active ? 1.7 : 1.25;
      ctx.strokeStyle = active ? color('accent') : '#79776b';
      ctx.stroke();
      ctx.restore();
    }
  });
  function choose(index, reveal) {
    current = index;
    updateArchive?.(index);
    buttons.forEach((button,i) => {
      button.setAttribute('aria-expanded', String(index === i));
      button.textContent = index === i ? 'Hide code' : 'Show code';
      const name = steps[i].querySelector('h3').textContent;
      button.setAttribute('aria-label', button.textContent + ' for ' + name);
    });
    panel.hidden = index < 0;
    if (index < 0) panel.replaceChildren();
    if (index >= 0) {
      if (!panel.childElementCount) panel.append(top, pre);
      const step = steps[index];
      const template = step.querySelector('template');
      const lines = template.dataset.lines;
      const file = step.querySelector('.ex-source');
      link.href = file.href + '#' + lines;
      link.textContent = file.firstChild.textContent.trim() + ' · ' + lines.replace(/L/g, '').replace('-', '–') + ' ↗';
      code.textContent = template.content.textContent;
      if (file.href.endsWith('.ultra')) highlightUltra(code);
      pre.setAttribute('aria-label', step.querySelector('h3').textContent);
      placePanel();
      if (reveal) {
        buttons[index].focus({preventScroll:true});
        const bounds = panel.getBoundingClientRect();
        if (bounds.bottom > innerHeight || buttons[index].getBoundingClientRect().top < 0) {
          buttons[index].scrollIntoView({block:'start'});
        }
      }
    }
    redraw?.();
  }
  function dismiss() {
    if (current < 0) return;
    const index = current;
    choose(-1);
    buttons[index].focus();
  }
  buttons.forEach((button, index) => {
    button.hidden = false;
    button.setAttribute('aria-controls', panel.id);
    button.addEventListener('click', () => choose(current === index ? -1 : index, true));
  });
  list.classList.add('ex-interactive');
  close.addEventListener('click', dismiss);
  list.closest('.ex-walk').addEventListener('keydown', event => {
    if (event.key === 'Escape') return dismiss();
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const index = buttons.indexOf(event.target);
    if (index < 0) return;
    const dir = {ArrowLeft:-1, ArrowRight:1, ArrowUp:-1, ArrowDown:1}[event.key];
    if (!dir) return;
    event.preventDefault();
    const next = (index+dir+buttons.length)%buttons.length;
    if (current >= 0) choose(next, true);
    else buttons[next].focus();
  });
  choose(-1);
}

const directory = document.getElementById('ex-view');
const steps = document.querySelector('.ex-walk ol');
if (directory) library(directory);
if (steps) walkthrough(steps);


// Use Cosmic's lexical tokens for literals. Ultra has its own declarations,
// control words, and line comments. Preserve the source as copyable text.
function highlightUltra(code) {
  const source = code.textContent;
  const words = /\b(fn|io|tx|use|reg|state|inv|protocol|if|elif|else|for|in|end|break|continue|return|guard|while|expr|reg_bound|i64|u8|bytes|vec)\b/g;
  const output = document.createDocumentFragment();
  function mark(text, kind) {
    const span = document.createElement('span');
    span.className = 'ex-' + kind;
    span.textContent = text;
    output.append(span);
  }
  for (const [index, tokens] of tokenize(source).entries()) {
    if (index) output.append('\n');
    let comment = false;
    for (const {k, s} of tokens) {
      if (k === 'punct' && s.startsWith('#')) comment = true;
      if (comment || k === 'string' || k === 'number') {
        mark(s, comment ? 'comment' : k);
        continue;
      }
      // Plain Cosmic tokens may contain multiple words and spaces.
      s.split(words).forEach((part, i) => {
        if (i % 2) mark(part, /^(i64|u8|bytes|vec)$/.test(part) ? 'type' : 'keyword');
        else if (part) output.append(part);
      });
    }
  }
  if (output.textContent === source) code.replaceChildren(output);
}
const source = document.querySelector('.ex-section .ex-code code');
if (source) highlightUltra(source);

// Prefer breaking long paths at a slash. The commands still copy verbatim.
for (const code of document.querySelectorAll('.ex-command code')) {
  const parts = code.textContent.split('/');
  code.replaceChildren(parts[0]);
  for (const part of parts.slice(1)) code.append('/', document.createElement('wbr'), part);
}
