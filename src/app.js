// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Интерфейс: настройка бота, привязка Telegram, состояние ПК, таймер, журнал.

'use strict';

const T = window.__TAURI__;
const invoke = T.core.invoke;
const listen = T.event.listen;

// ---------- Состояние ----------
const S = {
  page: 'home',
  status: null,
  stats: null,
  journal: [],
  freshTs: 0,         // события новее — подсвечиваются
  jfilter: 'all',
  autostart: false,
  info: null,
  qr: null,
  qrFor: '',
  editToken: false,
  busy: '',
  timerAction: 'shutdown',
};

const PAGES = [
  { id: 'home', label: 'Главная', icon: '' },
  { id: 'connect', label: 'Подключение', icon: '' },
  { id: 'journal', label: 'Журнал', icon: '' },
  { id: 'settings', label: 'Настройки', icon: '' },
];

// ---------- Утилиты ----------
const $ = (s, r = document) => r.querySelector(s);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const I = (g) => `<i class="i">${g}</i>`;

function plural(n, one, few, many) {
  const a = Math.abs(n) % 100, b = a % 10;
  if (a > 10 && a < 20) return many;
  if (b > 1 && b < 5) return few;
  if (b === 1) return one;
  return many;
}
const gb = (b) => {
  const g = b / 1073741824;
  return g >= 100 ? Math.round(g) : g.toFixed(1).replace('.', ',');
};
function fmtDur(sec) {
  const d = Math.floor(sec / 86400), h = Math.floor(sec % 86400 / 3600), m = Math.floor(sec % 3600 / 60);
  if (d) return `${d} д ${h} ч`;
  if (h) return `${h} ч ${m} мин`;
  return `${Math.max(m, 1)} мин`;
}
const fmtTime = (ms) => new Date(ms).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
const fmtTimeS = (ms) => new Date(ms).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
function fmtDay(ms) {
  const d = new Date(ms), t = new Date();
  const day0 = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day0(t) - day0(d)) / 86400000);
  if (diff === 0) return 'Сегодня';
  if (diff === 1) return 'Вчера';
  return d.toLocaleDateString('ru-RU', { day: 'numeric', month: 'long', year: d.getFullYear() === t.getFullYear() ? undefined : 'numeric' });
}
function countdown(at) {
  const s = Math.max(0, Math.round((at - Date.now()) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), ss = s % 60;
  const p = (x) => String(x).padStart(2, '0');
  return h ? `${h}:${p(m)}:${p(ss)}` : `${p(m)}:${p(ss)}`;
}

const ACTIONS = {
  shutdown: { verb: 'Выключение', icon: '' },
  shutdownForce: { verb: 'Выключение', icon: '' },
  restart: { verb: 'Перезагрузка', icon: '' },
  restartForce: { verb: 'Перезагрузка', icon: '' },
  sleep: { verb: 'Сон', icon: '' },
  hibernate: { verb: 'Гибернация', icon: '' },
  lock: { verb: 'Блокировка', icon: '' },
  logoff: { verb: 'Выход', icon: '' },
};

// ---------- Уведомления и диалоги ----------
function toast(text, kind = 'info') {
  const icon = { info: '', success: '', error: '' }[kind];
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.innerHTML = `${I(icon)}<span>${esc(text)}</span>`;
  $('#toasts').append(el);
  setTimeout(() => { el.classList.add('out'); setTimeout(() => el.remove(), 260); }, kind === 'error' ? 6000 : 3200);
}

function confirmDlg(title, text, ok = 'Да', danger = false) {
  return new Promise((resolve) => {
    const w = document.createElement('div');
    w.className = 'modal-wrap';
    w.innerHTML = `<div class="modal"><div class="m-body"><div class="m-title">${esc(title)}</div><div class="m-text">${esc(text)}</div></div>
      <div class="m-foot"><button class="btn accent ${danger ? 'danger' : ''}" data-r="1">${esc(ok)}</button><button class="btn" data-r="0">Отмена</button></div></div>`;
    const done = (v) => { w.remove(); document.removeEventListener('keydown', key); resolve(v); };
    const key = (e) => { if (e.key === 'Escape') done(false); };
    w.addEventListener('click', (e) => {
      const b = e.target.closest('[data-r]');
      if (b) done(b.dataset.r === '1');
      else if (e.target === w) done(false);
    });
    document.addEventListener('keydown', key);
    document.body.append(w);
    $('[data-r="1"]', w).focus();
  });
}

async function call(cmd, args, okMsg) {
  try {
    const r = await invoke(cmd, args);
    if (okMsg) toast(okMsg, 'success');
    return r;
  } catch (e) {
    toast(String(e), 'error');
    throw e;
  }
}

// ---------- Навигация ----------
function renderNav() {
  $('#nav').innerHTML = PAGES.map((p) => {
    let badge = '';
    const st = S.status;
    if (p.id === 'connect' && st && (!st.cfg.hasToken || !st.cfg.ownerId)) badge = '<span class="badge accent">1</span>';
    return `<button class="nav-item ${S.page === p.id ? 'active' : ''}" data-nav="${p.id}">${I(p.icon)}<span>${p.label}</span>${badge}</button>`;
  }).join('');
}

function connView() {
  const st = S.status;
  if (!st) return { cls: 'wait', dot: '', icon: '', title: 'Загрузка…', sub: '' };
  const c = st.cfg;
  switch (st.conn.state) {
    case 'setup':
      return { cls: 'off', dot: '', icon: '', title: 'Бот ещё не настроен', sub: 'Три шага — и компьютером можно управлять из Telegram', pill: 'Не настроен' };
    case 'off':
      return { cls: 'off', dot: '', icon: '', title: 'Бот выключен', sub: 'Команды из Telegram сейчас не принимаются', pill: 'Выключен' };
    case 'connecting':
      return { cls: 'wait', dot: 'paused', icon: '', title: 'Подключение к Telegram…', sub: `@${esc(c.botUsername)}`, pill: 'Подключение' };
    case 'error':
      return { cls: 'err', dot: 'err', icon: '', title: 'Нет связи с Telegram', sub: esc(st.conn.error) + ' · переподключаюсь автоматически', pill: 'Нет связи' };
    default:
      if (!c.ownerId) {
        return { cls: 'wait', dot: 'paused', icon: '', title: 'Осталось привязать Telegram', sub: `Бот @${esc(c.botUsername)} работает — отсканируй QR-код в разделе «Подключение»`, pill: 'Ждёт привязки' };
      }
      return {
        cls: 'on', dot: 'on', icon: '', title: 'Пульт на связи',
        sub: `<span>@${esc(c.botUsername)}</span><span class="sep">·</span><span>владелец ${esc(c.ownerName)}</span>`,
        pill: 'В сети',
      };
  }
}

function renderPill() {
  const v = connView();
  $('#pill').innerHTML = `<i class="dot ${v.dot}"></i><span>${v.pill || ''}</span>`;
}

// ---------- Главная ----------
function heroHtml() {
  const v = connView();
  const st = S.status;
  const sw = st && st.cfg.hasToken
    ? `<label class="switch"><input type="checkbox" data-action="toggle" ${st.cfg.enabled ? 'checked' : ''}><span class="track"></span><span class="lbl">${st.cfg.enabled ? 'Вкл' : 'Выкл'}</span></label>`
    : `<button class="btn accent" data-nav="connect">Настроить</button>`;
  return `<div class="card hero ${v.cls}">
    <div class="hero-icon">${I(v.icon)}</div>
    <div class="hero-text"><div class="hero-title">${v.title}</div><div class="hero-sub">${v.sub}</div></div>
    <div class="hero-actions">${sw}</div>
  </div>`;
}

function stepsHtml() {
  const c = S.status?.cfg;
  if (!c || (c.hasToken && c.ownerId)) return '';
  const s1 = c.hasToken ? 'done' : 'now';
  const s2 = c.hasToken ? 'done' : '';
  const s3 = c.ownerId ? 'done' : c.hasToken ? 'now' : '';
  return `<h2>Первая настройка</h2><div class="steps">
    <div class="card step ${s1}"><div class="num"><span>1</span></div><div class="t">Создай бота</div>
      <div class="d">Напиши <b>@BotFather</b> в Telegram команду <kbd>/newbot</kbd>, придумай имя — он пришлёт токен.</div>
      <div><button class="btn" data-url="https://t.me/BotFather">${I('')}Открыть BotFather</button></div></div>
    <div class="card step ${s2 || (c.hasToken ? 'done' : '')}"><div class="num"><span>2</span></div><div class="t">Вставь токен</div>
      <div class="d">Скопируй токен из сообщения BotFather и вставь его в разделе «Подключение».</div>
      <div><button class="btn ${c.hasToken ? '' : 'accent'}" data-nav="connect">${c.hasToken ? 'Готово' : 'Вставить токен'}</button></div></div>
    <div class="card step ${s3}"><div class="num"><span>3</span></div><div class="t">Привяжи Telegram</div>
      <div class="d">Отсканируй QR-код телефоном — бот запомнит тебя и будет слушаться только тебя.</div>
      <div><button class="btn ${s3 === 'now' ? 'accent' : ''}" data-nav="connect" ${c.hasToken ? '' : 'disabled'}>Показать QR-код</button></div></div>
  </div>`;
}

function meter(frac) {
  const p = Math.max(0, Math.min(1, frac)) * 100;
  const cls = p > 90 ? 'bad' : p > 75 ? 'warn' : '';
  return `<div class="meter"><div class="${cls}" style="width:${p.toFixed(1)}%"></div></div>`;
}

function tilesHtml() {
  const s = S.stats;
  if (!s) return [0, 1, 2, 3].map(() => '<div class="card tile"><div class="skeleton" style="height:70px"></div></div>').join('');
  const ram = s.ramUsed / Math.max(1, s.ramTotal);
  const sys = (s.disks.find((d) => /^C:?$/i.test(d.mount)) || s.disks[0]);
  const gpuOrDisk = s.gpu
    ? `<div class="card tile"><div class="k">${I('')}Видеокарта</div>
        <div class="v">${s.gpu.load}<small>%</small><small>· ${s.gpu.temp}°C</small></div>${meter(s.gpu.load / 100)}
        <div class="sub">${esc(s.gpu.name)}</div></div>`
    : sys
      ? `<div class="card tile"><div class="k">${I('')}Диск ${esc(sys.mount)}</div>
        <div class="v">${gb(sys.free)}<small>ГБ свободно</small></div>${meter(1 - sys.free / Math.max(1, sys.total))}
        <div class="sub">из ${gb(sys.total)} ГБ</div></div>`
      : '';
  return `
    <div class="card tile"><div class="k">${I('')}Процессор</div>
      <div class="v">${Math.round(s.cpu)}<small>%</small></div>${meter(s.cpu / 100)}
      <div class="sub" title="${esc(s.cpuName)}">${esc(s.cpuName)}</div></div>
    <div class="card tile"><div class="k">${I('')}Память</div>
      <div class="v">${gb(s.ramUsed)}<small>ГБ</small></div>${meter(ram)}
      <div class="sub">${Math.round(ram * 100)}% из ${gb(s.ramTotal)} ГБ</div></div>
    ${gpuOrDisk}
    <div class="card tile"><div class="k">${I('')}Работает</div>
      <div class="v sm">${fmtDur(s.uptime)}</div>
      <div class="sub">${esc(s.host)} · ${esc(s.ip || 'нет сети')}</div></div>`;
}

function timerHtml() {
  const t = S.status?.timer;
  if (t) {
    const a = ACTIONS[t.action] || ACTIONS.shutdown;
    return `<div class="card timer-card">
      <div class="row-icon">${I(a.icon)}</div>
      <div class="big-num" data-countdown="${t.at}">${countdown(t.at)}</div>
      <div class="body"><div>${a.verb} в <b>${fmtTime(t.at)}</b></div><div class="small muted">За минуту до срабатывания бот пришлёт напоминание с кнопкой отмены</div></div>
      <div class="btn-row"><button class="btn" data-action="timer-plus">+15 мин</button><button class="btn danger" data-action="timer-cancel">${I('')}Отменить</button></div>
    </div>`;
  }
  const seg = [['shutdown', 'Выключить'], ['sleep', 'Сон'], ['restart', 'Перезагрузить']]
    .map(([id, l]) => `<button class="${S.timerAction === id ? 'on' : ''}" data-timer-action="${id}">${l}</button>`).join('');
  const chips = [[15, '15 мин'], [30, '30 мин'], [60, '1 час'], [90, '1,5 часа'], [120, '2 часа'], [180, '3 часа']]
    .map(([m, l]) => `<button class="btn sm" data-timer="${m}">${l}</button>`).join('');
  return `<div class="card timer-card">
    <div class="row-icon muted">${I('')}</div>
    <div class="body"><div class="seg">${seg}</div></div>
    <div class="chips-row">${chips}</div>
  </div>`;
}

const J_ICON = { cmd: '', info: '', warn: '', error: '' };

function jrow(e) {
  return `<div class="row jrow ${e.ts > S.freshTs ? 'new' : ''}">
    <div class="row-icon ${e.kind}">${I(J_ICON[e.kind] || J_ICON.info)}</div>
    <div class="row-main"><div class="row-title selectable">${esc(e.text)}</div></div>
    <div class="row-meta">${fmtTimeS(e.ts)}</div></div>`;
}

function pageHome() {
  const recent = S.journal.slice(0, 6);
  return `<h1>Главная</h1>
    ${heroHtml()}
    ${stepsHtml()}
    <h2>Компьютер</h2>
    <div class="tiles" id="tiles">${tilesHtml()}</div>
    <h2>Таймер</h2>
    ${timerHtml()}
    <h2>Последние события <span class="spacer"></span>${S.journal.length ? '<button class="link" data-nav="journal">Весь журнал</button>' : ''}</h2>
    ${recent.length ? `<div class="list">${recent.map(jrow).join('')}</div>` : `<div class="card empty">${I('')}Здесь появятся команды из Telegram</div>`}`;
}

// ---------- Подключение ----------
function pageConnect() {
  const st = S.status;
  if (!st) return '';
  const c = st.cfg;
  const bot = c.hasToken && !S.editToken
    ? `<div class="stack"><div class="card setting">
        ${I('')}
        <div class="body"><div class="title">@${esc(c.botUsername || '…')}</div>
          <div class="desc">Токен зашифрован средствами Windows и хранится только на этом компьютере</div></div>
        <div class="ctrl">
          <button class="btn" data-url="https://t.me/${esc(c.botUsername)}" ${c.botUsername ? '' : 'disabled'}>${I('')}Открыть</button>
          <button class="btn" data-action="edit-token">Сменить токен</button>
          <button class="btn icon subtle" data-action="remove-token" title="Удалить токен">${I('')}</button>
        </div></div></div>`
    : `<div class="card">
        <ol class="howto">
          <li>Открой <button class="link" data-url="https://t.me/BotFather">@BotFather</button> в Telegram и отправь <kbd>/newbot</kbd></li>
          <li>Придумай название (например, <b>Мой ПК</b>) и имя бота, оканчивающееся на <b>bot</b></li>
          <li>BotFather пришлёт <b>токен</b> вида <kbd>123456789:AAH…</kbd> — скопируй его сюда</li>
        </ol>
        <div class="token-row">
          <input class="input" id="token" type="password" placeholder="Вставь токен бота" autocomplete="off" spellcheck="false">
          <button class="btn subtle icon" data-action="peek" title="Показать">${I('')}</button>
          <button class="btn accent" data-action="save-token" ${S.busy === 'token' ? 'disabled' : ''}>${S.busy === 'token' ? 'Проверяю…' : 'Подключить'}</button>
          ${S.editToken ? '<button class="btn" data-action="cancel-token">Отмена</button>' : ''}
        </div>
      </div>`;

  let owner;
  if (c.ownerId) {
    const initial = (c.ownerName || '?').trim()[0]?.toUpperCase() || '?';
    owner = `<div class="card owner">
      <div class="avatar">${esc(initial)}</div>
      <div class="who"><div class="n">${esc(c.ownerName)}</div><div class="small muted">Telegram id ${c.ownerId} · только этот аккаунт может управлять компьютером</div></div>
      <div class="btn-row">
        <button class="btn" data-action="test" ${S.busy === 'test' ? 'disabled' : ''}>${I('')}Проверить связь</button>
        <button class="btn danger" data-action="unpair">Отвязать</button>
      </div></div>`;
  } else if (c.hasToken) {
    const code = String(st.pairCode).split('').map((d) => `<span>${d}</span>`).join('');
    const qr = S.qr ? S.qr : `<div class="small">${c.botUsername ? 'Генерирую…' : 'QR появится, когда бот подключится к Telegram'}</div>`;
    owner = `<div class="card pair">
      <div class="qr ${S.qr ? '' : 'empty'}">${qr}</div>
      <div>
        <div class="hero-title" style="font-size:18px">Отсканируй камерой телефона</div>
        <div class="muted">Откроется чат с ботом — нажми <b>«Запустить»</b>. Или отправь боту этот код:</div>
        <div class="code selectable">${code}</div>
        <div class="btn-row">
          <button class="btn accent" data-url="https://t.me/${esc(c.botUsername)}?start=${esc(st.pairCode)}" ${c.botUsername ? '' : 'disabled'}>${I('')}Открыть бота</button>
          <button class="btn" data-action="new-code">${I('')}Новый код</button>
        </div>
        <div class="hint">${I('')}Бот подчиняется только тому, кто первым пришлёт код. Остальным он отвечает «Доступ запрещён».</div>
      </div></div>`;
  } else {
    owner = `<div class="card empty">${I('')}Сначала подключи бота — шаг выше</div>`;
  }

  return `<h1>Подключение</h1>
    <h2>Бот</h2>${bot}
    <h2>Владелец</h2>${owner}
    <h2>Как выглядит пульт в Telegram</h2>
    <div class="grid2">
      <div class="card tg-preview">
        <div class="bubble"><b>🖥 ${esc(st.host)}</b><br>🟢 В сети · работает 2 ч 5 мин<br><br>CPU <b>8%</b> · RAM <b>41%</b> · 🔊 35%</div>
        <div class="kb"><span>⚡ Питание</span><span>⏲ Таймер</span><span>📊 Состояние</span><span>🖼 Скриншот</span><span>📁 Файлы</span><span>📋 Буфер обмена</span><span>🔊 Звук</span><span>🧩 Программы</span><span>🧰 Ещё</span><span class="wide">🔒 Заблокировать</span></div>
      </div>
      <div class="card">
        <div style="font-weight:600;margin-bottom:10px">Команды</div>
        <div class="cmds">
          <kbd>/menu</kbd><span>главное меню с кнопками</span>
          <kbd>/screen</kbd><span>скриншот экрана</span>
          <kbd>/stats</kbd><span>процессор, память, видеокарта, диски</span>
          <kbd>/shutdown</kbd><span>выключить (ещё /restart, /sleep, /lock)</span>
          <kbd>/timer 30</kbd><span>выключить через 30 минут, /cancel — отмена</span>
          <kbd>/volume 40</kbd><span>громкость 40%</span>
          <kbd>/apps</kbd><span>запущенные программы</span>
          <kbd>/files</kbd><span>диски и папки — любой файл до 50 МБ</span>
          <kbd>/rec</kbd><span>короткая запись экрана (GIF)</span>
          <kbd>/type</kbd><span>напечатать текст на ПК, /keys и /mouse — управление</span>
          <kbd>/say</kbd><span>показать сообщение на экране ПК</span>
          <kbd>/hide</kbd><span>скрыть пульт из трея (вернуть — /show)</span>
          <kbd>/clip</kbd><span>что сейчас в буфере обмена</span>
          <kbd>📎 файл</kbd><span>пришли — сохранится на ПК (до 20 МБ)</span>
          <kbd>✍ текст</kbd><span>пришли — положу в буфер обмена</span>
        </div>
      </div>
    </div>
    <h2>Включение компьютера издалека</h2>
    <div class="infobar info">${I('')}<div class="body">
      <b>Выключенный компьютер не может принять команду</b> — программа на нём не работает.
      Включать его можно через <b>Wake-on-LAN</b>: «волшебный пакет» в локальную сеть отправляет роутер или другое
      устройство, которое всегда включено. Для этого ПК должен быть подключён <b>кабелем</b>, а в BIOS и в свойствах
      сетевой карты включена опция Wake-on-LAN. Пока ПК спит (а не выключен), это работает надёжнее всего —
      поэтому для коротких перерывов удобнее команда «Сон».
    </div></div>`;
}

// ---------- Журнал ----------
function pageJournal() {
  const f = S.jfilter;
  const list = S.journal.filter((e) => f === 'all' || (f === 'cmd' ? e.kind === 'cmd' : e.kind === 'warn' || e.kind === 'error'));
  const seg = [['all', 'Все'], ['cmd', 'Команды'], ['warn', 'Проблемы']]
    .map(([id, l]) => `<button class="${f === id ? 'on' : ''}" data-jfilter="${id}">${l}</button>`).join('');
  let html = '', day = '';
  for (const e of list.slice(0, 300)) {
    const d = fmtDay(e.ts);
    if (d !== day) {
      if (day) html += '</div>';
      html += `<div class="day-head">${d}</div><div class="list">`;
      day = d;
    }
    html += jrow(e);
  }
  if (day) html += '</div>';
  return `<h1>Журнал <span class="spacer"></span><div class="seg">${seg}</div>
      <button class="btn" data-action="journal-clear" ${S.journal.length ? '' : 'disabled'}>${I('')}Очистить</button></h1>
    ${html || `<div class="card empty">${I('')}Пока пусто</div>`}`;
}

// ---------- Настройки ----------
function sw(key, on) {
  return `<label class="switch"><input type="checkbox" data-pref="${key}" ${on ? 'checked' : ''}><span class="track"></span><span class="lbl">${on ? 'Вкл' : 'Выкл'}</span></label>`;
}

function pageSettings() {
  const c = S.status?.cfg;
  if (!c) return '';
  const theme = localStorage.getItem('pcr-theme') || 'system';
  const tseg = [['system', 'Как в Windows'], ['light', 'Светлая'], ['dark', 'Тёмная']]
    .map(([id, l]) => `<button class="${theme === id ? 'on' : ''}" data-theme-set="${id}">${l}</button>`).join('');
  const info = S.info || {};
  return `<h1>Настройки</h1>
    <h2>Безопасность</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Подтверждать опасные действия</div>
        <div class="desc">Выключение, перезагрузка, сон и закрытие программ — только после кнопки «Да» в течение минуты</div></div>
        <div class="ctrl">${sw('confirmDangerous', c.confirmDangerous)}</div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Сообщать о посторонних</div>
        <div class="desc">Если боту напишет кто-то другой, ты получишь уведомление с его именем</div></div>
        <div class="ctrl">${sw('notifyIntruders', c.notifyIntruders)}</div></div>
    </div>
    <h2>Уведомления</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Когда компьютер включился или проснулся</div>
        <div class="desc">Бот напишет «Компьютер включён», когда он был в сети до этого и не выключался ли аварийно</div></div>
        <div class="ctrl">${sw('notifyStartup', c.notifyStartup)}</div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Когда компьютер выключается или засыпает</div>
        <div class="desc">«Компьютер завершает работу» при выключении, перезагрузке и выходе из системы, «уходит в сон» — при сне</div></div>
        <div class="ctrl">${sw('notifyShutdown', c.notifyShutdown)}</div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Когда кто-то вошёл в Windows</div>
        <div class="desc">Уведомление при входе в систему или разблокировке сеанса на компьютере</div></div>
        <div class="ctrl">${sw('notifyLogon', c.notifyLogon)}</div></div>
    </div>
    <h2>Быстрый запуск</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Программы для кнопок в Telegram</div>
        <div class="desc">Их можно запускать с телефона: бот → «Ещё» → «Быстрый запуск»</div></div>
        <div class="ctrl"><button class="btn accent" data-action="shortcut-add">Добавить программу</button></div></div>
      ${(c.shortcuts && c.shortcuts.length)
        ? `<div class="list">${c.shortcuts.map((s, i) => `<div class="row">
            <div class="row-main"><div class="row-title">${esc(s.name)}</div><div class="row-sub selectable">${esc(s.path)}</div></div>
            <div class="row-actions"><button class="btn danger" data-action="shortcut-remove" data-idx="${i}">Удалить</button></div></div>`).join('')}</div>`
        : `<div class="card empty">${I('')}Пока ничего не добавлено</div>`}
    </div>
    <h2>Скрытый режим</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Скрыть значок из трея</div>
        <div class="desc">Значок пропадёт, но пульт продолжит работать. Вернуть значок и закрыть программу можно будет только командой из Telegram (/show, /quit). Удобно, если за ПК может сесть кто-то ещё.</div></div>
        <div class="ctrl"><label class="switch"><input type="checkbox" data-action="tray-hidden" ${c.trayHidden ? 'checked' : ''}><span class="track"></span><span class="lbl">${c.trayHidden ? 'Скрыт' : 'Виден'}</span></label></div></div>
    </div>
    <h2>Файлы</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Папка для файлов из Telegram</div>
        <div class="desc">Сюда сохраняется всё, что ты присылаешь боту</div>
        <div class="desc selectable path">${esc(c.filesDir)}</div></div>
        <div class="ctrl"><button class="btn" data-action="files-open">Открыть</button>
          <button class="btn" data-action="files-pick">Изменить…</button>
          ${c.filesDirCustom ? '<button class="btn subtle" data-action="files-reset" title="Вернуть «Загрузки\PC Remote»">Сбросить</button>' : ''}</div></div>
    </div>
    <h2>Система</h2>
    <div class="stack">
      <div class="card setting">${I('')}<div class="body"><div class="title">Запускать вместе с Windows</div>
        <div class="desc">Без этого пульт не будет работать после перезагрузки</div></div>
        <div class="ctrl"><label class="switch"><input type="checkbox" data-action="autostart" ${S.autostart ? 'checked' : ''}><span class="track"></span><span class="lbl">${S.autostart ? 'Вкл' : 'Выкл'}</span></label></div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Запускать свёрнутым в трей</div>
        <div class="desc">Окно не будет появляться при запуске — программа сразу работает в фоне</div></div>
        <div class="ctrl">${sw('startMinimized', c.startMinimized)}</div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Тема</div></div>
        <div class="ctrl"><div class="seg">${tseg}</div></div></div>
      <div class="card setting">${I('')}<div class="body"><div class="title">Папка программы</div>
        <div class="desc selectable">${esc(info.dataDir || '')}</div></div>
        <div class="ctrl"><button class="btn" data-action="open-data">Открыть</button></div></div>
    </div>
    <h2>О программе</h2>
    <div class="card about"><img src="icon.png" alt="">
      <div><div class="name">PC Remote ${esc(info.version || '')}</div>
      <div class="small muted">Управление компьютером из Telegram · by MaDi75</div>
      <div class="small faint">© 2026 MaDi75. Все права защищены.</div></div>
    </div>`;
}

// ---------- Отрисовка ----------
const RENDER = { home: pageHome, connect: pageConnect, journal: pageJournal, settings: pageSettings };

function typing() {
  const a = document.activeElement;
  return a && a.tagName === 'INPUT' && a.type !== 'checkbox' && $('#page').contains(a);
}

function render(force = false) {
  renderNav();
  renderPill();
  if (!force && typing()) return;
  const keep = $('#scroll').scrollTop;
  $('#page').innerHTML = RENDER[S.page]();
  $('#scroll').scrollTop = keep;
  if (S.page === 'connect') ensureQr();
}

function go(page) {
  if (S.page === page) return;
  S.page = page;
  S.editToken = false;
  $('#scroll').scrollTop = 0;
  const p = $('#page');
  p.style.animation = 'none';
  void p.offsetWidth;
  p.style.animation = '';
  render(true);
  if (page === 'home') refreshStats();
}

async function ensureQr() {
  const st = S.status;
  if (!st || st.cfg.ownerId || !st.cfg.botUsername) return;
  const key = `${st.cfg.botUsername}/${st.pairCode}`;
  if (S.qrFor === key) return;
  S.qrFor = key;
  S.qr = await invoke('pair_qr');
  if (S.page === 'connect') render();
}

async function refreshStats() {
  if (S.page !== 'home' || document.hidden) return;
  try {
    S.stats = await invoke('get_stats');
    const t = $('#tiles');
    if (t && S.page === 'home') t.innerHTML = tilesHtml();
  } catch { /* не страшно */ }
}

// ---------- События ----------
document.addEventListener('click', async (e) => {
  const nav = e.target.closest('[data-nav]');
  if (nav) return go(nav.dataset.nav);
  const url = e.target.closest('[data-url]');
  if (url) return invoke('open_url', { url: url.dataset.url });

  const ta = e.target.closest('[data-timer-action]');
  if (ta) { S.timerAction = ta.dataset.timerAction; return render(); }
  const tm = e.target.closest('[data-timer]');
  if (tm) {
    const minutes = Number(tm.dataset.timer);
    await call('set_timer', { minutes, action: S.timerAction }, `Таймер: ${ACTIONS[S.timerAction].verb.toLowerCase()} через ${minutes} мин`);
    return;
  }
  const jf = e.target.closest('[data-jfilter]');
  if (jf) { S.jfilter = jf.dataset.jfilter; return render(); }
  const th = e.target.closest('[data-theme-set]');
  if (th) { setTheme(th.dataset.themeSet); return render(); }

  const a = e.target.closest('[data-action]');
  if (!a || a.tagName === 'INPUT') return;
  const st = S.status;
  switch (a.dataset.action) {
    case 'peek': {
      const i = $('#token');
      i.type = i.type === 'password' ? 'text' : 'password';
      i.focus();
      break;
    }
    case 'save-token': return saveToken();
    case 'edit-token': S.editToken = true; render(true); $('#token')?.focus(); break;
    case 'cancel-token': S.editToken = false; render(true); break;
    case 'remove-token':
      if (await confirmDlg('Удалить токен?', 'Бот перестанет принимать команды, пока ты не подключишь его снова. Привязка владельца сохранится.', 'Удалить', true)) {
        await call('remove_token', {}, 'Токен удалён');
      }
      break;
    case 'new-code': await call('new_pair_code'); break;
    case 'test':
      S.busy = 'test'; render(true);
      try { await call('send_test', {}, 'Сообщение отправлено — проверь Telegram'); } finally { S.busy = ''; render(true); }
      break;
    case 'unpair':
      if (await confirmDlg('Отвязать Telegram?', `${st.cfg.ownerName} больше не сможет управлять компьютером. Чтобы привязать снова, понадобится новый код.`, 'Отвязать', true)) {
        await call('unpair', {}, 'Владелец отвязан');
      }
      break;
    case 'timer-cancel': await call('cancel_timer', {}, 'Таймер отменён'); break;
    case 'timer-plus': {
      const t = st.timer;
      const left = Math.ceil((t.at - Date.now()) / 60000) + 15;
      await call('set_timer', { minutes: Math.min(1440, left), action: t.action }, 'Таймер продлён на 15 минут');
      break;
    }
    case 'journal-clear':
      if (await confirmDlg('Очистить журнал?', 'Все записи будут удалены.', 'Очистить', true)) {
        await invoke('journal_clear');
        S.journal = [];
        render();
      }
      break;
    case 'open-data': invoke('open_data_dir'); break;
    case 'files-open': await call('open_files_dir'); break;
    case 'files-pick':
      try {
        if (await invoke('pick_files_dir')) { toast('Папка для файлов изменена', 'success'); }
      } catch (err) { toast(String(err), 'error'); }
      break;
    case 'files-reset': await call('reset_files_dir', {}, 'Папка сброшена на «Загрузки\PC Remote»'); break;
    case 'shortcut-add':
      try {
        const path = await invoke('pick_exe');
        if (path) { await call('shortcut_add', { name: '', path }, 'Программа добавлена'); }
      } catch (err) { toast(String(err), 'error'); }
      break;
    case 'shortcut-remove':
      await call('shortcut_remove', { index: Number(a.dataset.idx) }, 'Удалено');
      break;
  }
});

document.addEventListener('change', async (e) => {
  const t = e.target;
  if (t.dataset.action === 'toggle') return invoke('set_enabled', { on: t.checked });
  if (t.dataset.action === 'autostart') {
    try { S.autostart = await invoke('set_autostart', { on: t.checked }); } catch (err) { toast(String(err), 'error'); }
    return render();
  }
  if (t.dataset.action === 'tray-hidden') {
    try { await invoke('set_tray_hidden', { hidden: t.checked }); toast(t.checked ? 'Пульт скрыт из трея' : 'Пульт показан в трее', 'success'); }
    catch (err) { toast(String(err), 'error'); }
    return;
  }
  if (t.dataset.pref) {
    const c = S.status.cfg;
    const prefs = {
      confirmDangerous: c.confirmDangerous, notifyStartup: c.notifyStartup,
      notifyIntruders: c.notifyIntruders, notifyShutdown: c.notifyShutdown, notifyLogon: c.notifyLogon,
      startMinimized: c.startMinimized,
      [t.dataset.pref]: t.checked,
    };
    await call('save_prefs', { prefs });
  }
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && e.target.id === 'token') saveToken();
});

async function saveToken() {
  const i = $('#token');
  const token = i?.value.trim();
  if (!token) { toast('Вставь токен от @BotFather', 'error'); i?.focus(); return; }
  S.busy = 'token';
  render(true);
  try {
    const name = await invoke('set_token', { token });
    S.editToken = false;
    toast(`Бот @${name} подключён`, 'success');
  } catch (err) {
    toast(String(err), 'error');
  } finally {
    S.busy = '';
    render(true);
    if (S.editToken || !S.status?.cfg.hasToken) { const n = $('#token'); if (n) { n.value = token; n.focus(); } }
  }
}

// ---------- Тема ----------
function setTheme(mode) {
  try { localStorage.setItem('pcr-theme', mode); } catch { /* приватный режим */ }
  applyTheme();
}
function applyTheme() {
  let mode = 'system';
  try { mode = localStorage.getItem('pcr-theme') || 'system'; } catch { /* нет хранилища */ }
  if (mode === 'system') document.documentElement.removeAttribute('data-theme');
  else document.documentElement.setAttribute('data-theme', mode);
  try { T.window.getCurrentWindow().setTheme(mode === 'system' ? null : mode); } catch { /* старый WebView */ }
}

// ---------- Старт ----------
(async function init() {
  applyTheme();
  const [status, journal, autostart, info] = await Promise.all([
    invoke('get_status'), invoke('journal_list'), invoke('get_autostart'), invoke('app_info'),
  ]);
  Object.assign(S, { status, journal, autostart, info, freshTs: Date.now() });
  if (!status.cfg.hasToken || !status.cfg.ownerId) S.page = status.cfg.hasToken ? 'connect' : 'home';
  render(true);
  refreshStats();

  await listen('status', (e) => {
    const prevOwner = S.status?.cfg.ownerId;
    S.status = e.payload;
    if (!prevOwner && e.payload.cfg.ownerId) toast(`Telegram привязан: ${e.payload.cfg.ownerName}`, 'success');
    render();
  });
  await listen('journal', (e) => {
    S.journal.unshift(e.payload);
    if (S.journal.length > 500) S.journal.pop();
    if (S.page === 'home' || S.page === 'journal') render();
  });

  setInterval(refreshStats, 3000);
  setInterval(() => {
    document.querySelectorAll('[data-countdown]').forEach((el) => { el.textContent = countdown(Number(el.dataset.countdown)); });
  }, 1000);
  document.addEventListener('visibilitychange', refreshStats);
})();
