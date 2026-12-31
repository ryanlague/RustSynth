'use strict';
const $ = (id) => document.getElementById(id);
const cards = new Map();
const clock = (seconds) =>
  [Math.floor(seconds / 60), seconds % 60].map((x) => String(x).padStart(2, '0')).join(':');
const title = (id) => id.replaceAll('_', ' ').replace(/\b\w/g, (c) => c.toUpperCase());
const label = (d) => d.character + ' · #' + d.id;
let state,
  selected = 1,
  alive = false,
  toastTimer,
  batteryEdit = null;

const icons = {
  play: 'M6 3L21 12L6 21Z',
  pause: 'M5 4H10V20H5ZM14 4H19V20H14Z',
  stop: 'M5 5H19V19H5Z',
};
function icon(name) {
  return (
    '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="' +
    icons[name] +
    '"/></svg>'
  );
}
// Each character gets a recognizable plumage, even at button size.
const colors = {
  robin: ['#7289a9', '#ff9562', '#455779'],
  wren: ['#c08461', '#ffdda8', '#905040'],
  sparrow: ['#e0b266', '#fff2ce', '#735545'],
  thrush: ['#8783c8', '#f9e1ce', '#504584'],
  nightingale: ['#d982ac', '#ffe1d8', '#954b87'],
  linnet: ['#dc696a', '#f4c9a0', '#904255'],
  finch: ['#f5cb52', '#fff3bb', '#ce792c'],
  oriole: ['#ff9942', '#ffdd86', '#332c42'],
  lark: ['#6dc6b3', '#cef3db', '#317d85'],
  starling: ['#5c96bf', '#93e5dc', '#364477'],
};
function bird(name) {
  const [body, chest, wing] = colors[name.toLowerCase()] || colors.robin;
  return `<svg viewBox="0 0 100 100" aria-hidden="true">
    <path fill="${wing}" d="M22 61Q9 52 4 56Q0 64 18 76Z"/>
    <path fill="${body}" d="M12 62Q13 16 53 15Q86 15 89 59C93 103 8 105 12 62Z"/>
    <path fill="${body}" d="M54 22Q28 1 33 15Q36 22 54 22M48 20Q41 0 53 11L61 22"/>
    <path fill="${chest}" d="M30 79C25 50 72 40 83 63C96 88 43 104 30 79"/>
    <path fill="${wing}" d="M46 56C30 39 10 58 15 74Q48 78 46 56"/>
    <path fill="none" stroke="#fff" opacity=".36" stroke-width="3" stroke-linecap="round" d="M24 66L31 62M32 69L38 65"/>
    <g fill="#1b2031"><circle cx="48" cy="40" r="4.7"/><circle cx="77" cy="40" r="4.7"/></g>
    <g fill="white"><circle cx="49" cy="38.5" r="1.6"/><circle cx="78" cy="38.5" r="1.6"/></g>
    <path fill="#aa4b32" d="M54 49Q64 64 72 49Z"/><path fill="#ffcc59" d="M54 49Q63 37 72 49Q64 53 54 49"/>
  </svg>`;
}
function warn(error) {
  $('toast').textContent = error.message;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($('toast').hidden = true), 4000);
}
async function post(action, params = {}) {
  const response = await fetch('/control', {
    method: 'POST',
    keepalive: action === 'button',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action, ...params }),
  });
  if (!response.ok) throw new Error(await response.text());
}
function act(action, params) {
  post(action, params).catch(warn);
}
function setText(node, value) {
  if (node.textContent !== value) node.textContent = value;
}
function select(id, scroll = false) {
  selected = id;
  batteryEdit = null;
  for (const [key, card] of cards) card.node.classList.toggle('selected', key === id);
  if (state) tools();
  if (scroll && innerWidth <= 970)
    document.querySelector('.tools').scrollIntoView({ behavior: 'smooth' });
}
// Keep polling from overwriting a drag. Commit once on release to avoid repeated flash writes.
function bindVolume(slider, action, params = {}) {
  const output = slider.nextElementSibling;
  let editing = false, keyboard = false, changed = false;
  function commit() {
    keyboard = editing = false;
    if (!changed) return;
    changed = false;
    act(action, { ...params, percent: +slider.value });
  }
  slider.onkeydown = (event) => {
    keyboard = /^(Arrow(Left|Right|Up|Down)|Home|End|Page(Up|Down))$/.test(event.key);
  };
  slider.oninput = () => {
    editing = true;
    setText(output, slider.value + '%');
  };
  slider.onchange = () => {
    changed = true;
    if (!keyboard) commit();
  };
  slider.onkeyup = slider.onblur = commit;
  slider.onpointerup = slider.onpointercancel = () => { editing = false; };
  return (value, connected) => {
    slider.disabled = !connected;
    if (!connected) keyboard = editing = changed = false;
    if (editing) return;
    slider.value = value ?? 0;
    setText(output, value == null ? '—' : value + '%');
  };
}
const masterVolume = bindVolume($('masterVolume'), 'master_volume');
const volumeLimit = bindVolume($('volumeLimit'), 'volume_limit');

function newCard(d) {
  const node = $('card').content.firstElementChild.cloneNode(true);
  const parts = {};
  const find = (cls) => (parts[cls] ??= node.querySelector('.' + cls));
  const { id } = d;
  const button = find('bird');
  button.innerHTML = bird(d.character);
  find('name').lastElementChild.textContent = d.character;
  const current = () => state.devices.find((v) => v.id === id);
  find('link').onclick = () => act('membership', { id, join: !current().member });
  node.onclick = (event) => select(id, event.target === find('test'));
  const cancel = bindButton(button, (edge) => post('button', { id, edge }), warn);
  const drawRing = bindRing(find('ring'), 10);
  const slider = find('playerVolume');
  slider.setAttribute('aria-label', label(d) + ' volume');
  const volume = bindVolume(slider, 'player_volume', { id });
  return { node, find, drawRing, cancel, volume, character: d.character };
}
function cardStatus(d) {
  if (d.hold) {
    if (d.claiming) return ['Taking lead', 'leader'];
    return [d.hold === 100 ? 'Powering off' : 'Release to cancel', 'warn'];
  }
  if (d.state === 'Off') return ['Off', 'off'];
  if (d.state === 'Connecting' || d.state === 'Waiting') return [d.state, 'blue'];
  if (d.state !== 'Connected') return [d.state, 'warn'];

  const tone = d.leader ? 'leader' : 'blue';
  if (d.playback === 'Held') return ['On hold', tone];
  if (d.playback === 'Playing') return [d.amplitude > 0.001 ? 'Playing' : 'Resting', tone];
  return ['Ready', tone];
}

function syncCards(devices) {
  // After a restart, an existing ID can refer to a different character.
  const matches = (d) => cards.get(d.id)?.character === d.character;
  if (cards.size === devices.length && devices.every(matches)) return;

  for (const [id, card] of cards) {
    if (devices.some((d) => d.id === id && d.character === card.character)) continue;
    card.cancel();
    card.node.remove();
    cards.delete(id);
  }
  let anchor = $('invite');
  for (const d of devices) {
    if (!cards.has(d.id)) cards.set(d.id, newCard(d));
    const { node } = cards.get(d.id);
    if (anchor.nextElementSibling !== node) anchor.after(node);
    anchor = node;
  }
  $('target').replaceChildren(...devices.map((d) => new Option(label(d), d.id)));
  if (!cards.has(selected)) select(devices[0].id);
}

function display(d) {
  const { node, find, drawRing, cancel, volume } = cards.get(d.id);
  setText(
    find('name').firstElementChild,
    (d.leader ? 'Conductor' : d.power ? 'Bandmate' : 'Figurine') +
      ' · ' +
      String(d.id).padStart(2, '0'),
  );
  node.classList.toggle('leader', d.leader);
  node.classList.toggle('selected', selected === d.id);
  const ready = d.state === 'Connected',
    playing = d.playback === 'Playing';
  volume(d.volume, ready || d.state === 'Audio error');
  const [status, tone] = cardStatus(d);
  const pill = find('pill');
  setText(pill, status);
  if (pill.dataset.tone !== tone) pill.dataset.tone = tone;
  const wake = d.state === 'Off' && d.battery > 0;
  const reconnect = d.state === 'Disconnected';
  const available = d.state !== 'Stopping' && (d.power || wake);
  const hint = wake ? 'Tap to power on and join' : reconnect ? 'Tap to rejoin' : '';
  find('bird').setAttribute('aria-label', label(d) + ' · ' + (hint || 'Gesture button'));
  if (!available) cancel();
  find('bird').disabled = !available;
  let chargeLabel = '';
  if (d.charging) {
    if (d.battery === 100) chargeLabel = 'Full · ';
    else if (d.drain && ready && playing) chargeLabel = 'Plugged in · ';
    else chargeLabel = 'Charging · ';
  }
  setText(find('charge'), chargeLabel + d.battery + '%');
  find('charge').classList.toggle('charging', d.charging);
  find('charge').classList.toggle('low', d.lowBattery);
  setText(
    find('tracks'),
    d.tracks.map(([id, name]) => name + ' · ' + id).join('  /  ') ||
      hint ||
      (d.battery === 0 ? 'Recharge to power on' : 'Waiting for parts'),
  );
  setText(find('error'), d.error || '');
  setText(find('link'), d.member ? 'Disconnect' : 'Reconnect');
  find('link').hidden = !d.power;
  find('link').disabled = d.state === 'Stopping';
  find('meter').firstElementChild.style.transform =
    'scaleX(' + ((ready && Math.sqrt(d.amplitude)) || 0) + ')';
  drawRing(d.pixels);
}
const target = () => state.devices.find((d) => d.id === selected);
function tools() {
  const d = target();
  if (!d) return;
  if (+$('target').value !== selected) $('target').value = selected;
  $('network').setAttribute('aria-checked', !d.online);
  $('charging').setAttribute('aria-checked', d.charging);
  $('drain').setAttribute('aria-checked', d.drain);
  $('fault').setAttribute('aria-checked', d.failed);
  setText(
    $('networkHint'),
    d.host
      ? 'Cuts the network host. The other players will form a new band.'
      : d.leader
        ? 'Losing the conductor stops the band and elects a replacement.'
        : 'Cuts this player’s connection to the band.',
  );
  if (batteryEdit === null) {
    $('battery').value = d.battery;
    setText($('percent'), d.battery + '%');
  }
  $('cut').disabled = !d.power || d.state === 'Stopping';
  $('remove').hidden = state.devices.length === 1;
}
function transportPlayer() {
  return state.devices.find((d) => d.id === state.transportId);
}
let allSongs = [];
function syncSong(song) {
  const picker = $('song');
  const owner = state.owner || '';
  if (picker.dataset.owner !== owner) {
    picker.dataset.owner = owner;
    const names = state.ownedSongs ?? allSongs;
    picker.replaceChildren(...names.map((name) => new Option(title(name), name)));
    setText($('songLabel'), owner ? owner + ' songs' : 'Song');
  } else if (document.activeElement === picker || picker.value === song) return;

  // A remote conductor can be playing a song that isn't installed here.
  picker.querySelector('[data-remote]')?.remove();
  picker.value = song;
  if (song && picker.selectedIndex === -1) {
    const option = new Option(title(song), song, false, true);
    option.dataset.remote = '';
    picker.add(option);
  }
}
function draw(next) {
  state = next;
  syncCards(state.devices);
  const player = transportPlayer();
  masterVolume(state.masterVolume, !!player);
  volumeLimit(state.volumeLimit, !!player);
  const effective = Math.min(state.masterVolume, state.volumeLimit);
  setText($('effectiveVolume'), !player ? 'Waiting for band' :
    effective === 0 ? 'Band muted' : 'Band output · ' + effective + '%');
  const playing = player?.playback === 'Playing';
  const connection = $('connection');
  setText(connection, state.network);
  connection.dataset.tone = player ? 'mint' : 'off';
  connection.title = !player
    ? 'Waiting for a simulated figurine to connect'
    : player.host
      ? 'Network host · ' + label(player)
      : 'Network host · another device';
  setText($('count'), state.devices.length + ' / ' + state.limit);
  $('invite').hidden = state.devices.length !== 1;
  $('add').disabled = state.devices.length >= state.limit;
  $('play').disabled = $('stop').disabled = $('song').disabled = !player || state.pending || state.busy;
  const action = playing ? 'Pause' : 'Play';
  if ($('play').textContent.trim() !== action)
    $('play').innerHTML = icon(action.toLowerCase()) + action;
  syncSong(state.song);
  setText(
    $('playback'),
    state.queued
      ? 'Queued'
      : state.pending
        ? 'Scheduled'
        : player
          ? player.playback === 'Held'
            ? 'On hold'
            : player.playback
          : 'Waiting',
  );
  setText($('beat'), playing ? (player.beat + 1).toFixed(1) : '—');
  setText($('output'), state.silent ? 'Silent' : 'Speakers');
  state.devices.forEach(display);
  tools();
  const log = JSON.stringify(state.log);
  if ($('events').dataset.log !== log) {
    $('events').dataset.log = log;
    $('events').replaceChildren(
      ...state.log.map(([time, text]) => {
        const item = document.createElement('li'),
          stamp = document.createElement('time');
        stamp.textContent = clock(time);
        item.append(stamp, text);
        return item;
      }),
    );
  }
}
$('stop').innerHTML = icon('stop');
$('play').onclick = () =>
  act(transportPlayer()?.playback === 'Playing' ? 'pause' : 'play');
$('stop').onclick = () => act('stop');
$('song').onchange = (e) => {
  act('song', { name: e.target.value });
  e.target.blur();
};
$('invite').onclick = $('add').onclick = () => $('chooser').showModal();
$('close').onclick = () => $('chooser').close();
$('target').onchange = (e) => select(+e.target.value);
$('reset').onclick = () => act('reset_faults');
$('network').onclick = () => act('link', { id: selected, online: !target().online });
$('fault').onclick = () => act('audio', { id: selected, failed: !target().failed });
for (const action of ['charging', 'drain']) {
  $(action).onclick = () => act(action, { id: selected, on: !target()[action] });
}
$('cut').onclick = () => act('power', { id: selected, on: false });
$('remove').onclick = () => act('remove', { id: selected });
$('battery').oninput = (e) => {
  batteryEdit = selected;
  $('percent').textContent = e.target.value + '%';
};
$('battery').onchange = (e) => {
  if (batteryEdit === selected) act('battery', { id: selected, percent: +e.target.value });
  batteryEdit = null;
};
document
  .querySelectorAll('[data-charge]')
  .forEach((b) => (b.onclick = () => act('battery', { id: selected, percent: +b.dataset.charge })));
// Returning to the original slider value can end a drag without a change event.
$('battery').onpointerup = () =>
  setTimeout(() => {
    batteryEdit = null;
  }, 0);
$('battery').onpointercancel = $('battery').onblur = () => {
  batteryEdit = null;
};
window.onpagehide = window.onblur = () => {
  batteryEdit = null;
  cards.forEach((c) => c.cancel());
};
async function readJson(path) {
  const response = await fetch(path, { signal: AbortSignal.timeout(2500) });
  if (!response.ok) throw new Error(await response.text());
  return response.json();
}

async function loadCatalog() {
  const catalog = await readJson('/catalog');
  $('lowBattery').dataset.charge = catalog.lowBatteryPercent;
  allSongs = catalog.songs;
  $('characters').replaceChildren(
    ...catalog.characters.map((character) => {
      const item = document.createElement('button');
      item.innerHTML = bird(character);
      item.append(character);
      item.onclick = () => {
        $('chooser').close();
        act('add', { character });
      };
      return item;
    }),
  );
}
async function poll() {
  try {
    if (!alive) await loadCatalog();
    draw(await readJson('/state'));
    alive = true;
  } catch (error) {
    if (alive) {
      cards.forEach((c) => c.cancel());
      warn(error);
    }
    batteryEdit = null;
    alive = false;
    $('connection').title = '';
    $('connection').textContent = 'Disconnected';
    $('connection').dataset.tone = 'warn';
  }
  document.querySelector('main').inert = !alive;
  setTimeout(poll, alive ? 40 : 1000);
}
document.querySelector('main').inert = true;
poll();
