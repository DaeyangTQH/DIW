const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
const listen = (name, fn) => window.__TAURI__.event.listen(name, fn);

const pill = document.getElementById("pill");
const shell = document.getElementById("shell");
const wash = document.getElementById("wash");
const panels = {
  media: document.getElementById("panel-media"),
  focus: document.getElementById("panel-focus"),
  clip: document.getElementById("panel-clip"),
};
const tabs = {
  media: document.getElementById("tab-media"),
  focus: document.getElementById("tab-focus"),
  clip: document.getElementById("tab-clip"),
};

const ui = {
  title: document.getElementById("title"),
  titleText: document.getElementById("title-text"),
  subtitle: document.getElementById("subtitle"),
  art: document.getElementById("art"),
  elapsed: document.getElementById("elapsed"),
  remain: document.getElementById("remain"),
  fill: document.getElementById("fill"),
  bar: document.getElementById("bar"),
  note: document.getElementById("media-note"),
  idleLine: document.getElementById("idle-line"),
  idleArt: document.getElementById("idle-art"),
  lyrics: document.getElementById("lyrics-col"),
  lyricList: document.getElementById("lyric-list"),
  lyricSource: document.getElementById("lyric-source"),
  lyricQuery: document.getElementById("lyric-query"),
  lyricHits: document.getElementById("lyric-hits"),
  lyricSearch: document.getElementById("lyric-search"),
  lyricStage: document.getElementById("lyric-stage"),
  lyricPick: document.getElementById("lyric-pick"),
  date: document.getElementById("date"),
  battery: document.getElementById("battery"),
  collapse: document.getElementById("collapse"),
  tabs: document.getElementById("tabs"),
  focusTab: document.getElementById("focus-tab"),
  clipCount: document.getElementById("clip-count"),
  clock: document.getElementById("clock"),
  focusToggle: document.getElementById("focus-toggle"),
  focusNote: document.getElementById("focus-note"),
  focusLabel: document.getElementById("focus-label"),
  focusSound: document.getElementById("focus-sound"),
  clipList: document.getElementById("clip-list"),
  clipSearch: document.getElementById("clip-search"),
  iconPlay: document.getElementById("icon-play"),
  iconPause: document.getElementById("icon-pause"),
  toggle: document.getElementById("toggle"),
};

const state = {
  tab: "media",
  expanded: false,
  playback: null,
  lyrics: null,
  hits: [],
  hitIndex: 0,
  picking: false,
  lyricTrack: "",
  nudge: 0,
  artUrl: "",
  artId: "",
  accent: "",
  clips: [],
  filter: "all",
  query: "",
  focus: { minutes: 25, running: false, endsAt: 0, left: 25 * 60_000, paused: false, sessions: 0, chime: true },
  battery: null,
  lyricNodes: [],
  lyricIndex: -2,
};

const anchor = { position: 0, at: performance.now(), playing: false, duration: 0 };

function positionNow() {
  if (!anchor.playing) return anchor.position;
  return Math.min(anchor.duration || Infinity, anchor.position + (performance.now() - anchor.at));
}

function clock(ms) {
  const total = Math.max(0, Math.round(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function signed(ms) {
  const sign = ms < 0 ? "−" : "";
  return sign + clock(Math.abs(ms));
}

function showTab(name) {
  const swap = () => {
    state.tab = name;
    if (name !== "media") state.expanded = false;
    for (const key of Object.keys(panels)) {
      panels[key].hidden = key !== name;
      tabs[key].setAttribute("aria-selected", key === name ? "true" : "false");
    }
    applyChrome();
  };
  if (pill.classList.contains("open")) morph(swap);
  else {
    swap();
    fit();
  }
}

function applyChrome() {
  const open = state.expanded && state.tab === "media";
  pill.classList.toggle("expanded", open);
  ui.tabs.hidden = open;
  ui.date.hidden = !open;
  ui.collapse.hidden = !open;
  ui.lyrics.hidden = !open;
  const head = document.getElementById("player-head");
  const topEnd = document.querySelector(".top-end");
  if (open) head.append(ui.battery);
  else topEnd.prepend(ui.battery);
  if (open) {
    const now = new Date();
    const days = ["CN", "T2", "T3", "T4", "T5", "T6", "T7"];
    ui.date.textContent = `${days[now.getDay()]}, ${now.getDate()} thg ${now.getMonth() + 1}`;
  }
}

function setArtwork(trackId, url, accent, surface) {
  state.artId = trackId || "";
  state.artUrl = url || "";
  state.accent = accent || "";
  pill.style.setProperty("--accent", state.accent || "#f2f2f2");
  pill.style.setProperty("--surface", surface || "#161616");
  if (state.artUrl) {
    wash.src = state.artUrl;
    pill.classList.add("has-art");
  } else {
    wash.removeAttribute("src");
    pill.classList.remove("has-art");
  }
  paintArt();
}

function fillArt(node) {
  const title = state.playback?.title || "";
  node.replaceChildren();
  if (state.artUrl && state.artId && state.playback?.track_id === state.artId) {
    const img = document.createElement("img");
    img.alt = "";
    img.src = state.artUrl;
    node.append(img);
    return;
  }
  node.textContent = title.trim().charAt(0).toUpperCase() || "♪";
}

function paintArt() {
  fillArt(ui.art);
  fillArt(ui.idleArt);
}

function idleText() {
  const play = state.playback;
  if (!play || play.status !== "track") {
    return play?.status === "connecting" ? "Đang nối…" : "";
  }
  return currentLine() || play.title || "Không rõ tên";
}

let lineWidth = 0;

function fitLineToScreen(line) {
  line.style.transition = "none";
  line.style.fontSize = "";
  line.style.width = "auto";
  let target = Math.max(24, Math.ceil(line.scrollWidth));
  line.style.width = target + "px";
  const limit = Math.max(320, (screen.availWidth || 1280) - 8);
  for (let guard = 0; guard < 6 && shell.offsetWidth > limit; guard++) {
    const size = parseFloat(getComputedStyle(line).fontSize);
    const next = size * (limit / shell.offsetWidth);
    if (next >= size - 0.2) break;
    line.style.fontSize = Math.max(8, next).toFixed(2) + "px";
    line.style.width = "auto";
    target = Math.max(24, Math.ceil(line.scrollWidth));
    line.style.width = target + "px";
  }
  return target;
}

function paintIdle() {
  const next = idleText();
  const quiet = !next;
  pill.classList.toggle("quiet", quiet);
  ui.idleLine.hidden = quiet;
  if (quiet) {
    ui.idleLine.textContent = "";
    ui.idleLine.style.width = "";
    shell.style.minWidth = "";
    lineWidth = 0;
    return;
  }
  const changed = ui.idleLine.textContent !== next;
  if (!changed && lineWidth > 0) return;
  if (changed) ui.idleLine.textContent = next;
  const previous = lineWidth;
  const held = shell.offsetWidth;
  const line = ui.idleLine;
  const target = fitLineToScreen(line);
  if (!previous || target >= previous - 2) {
    shell.style.minWidth = "";
    line.style.width = target + "px";
    line.style.transition = "";
    lineWidth = target;
    return;
  }
  const ease = "width 420ms cubic-bezier(0.22, 1, 0.36, 1)";
  {
    shell.style.minWidth = held + "px";
    line.style.width = previous + "px";
    void line.offsetWidth;
    line.style.transition = ease;
    line.style.width = target + "px";
    line.addEventListener("transitionend", function release(event) {
      if (event.propertyName !== "width") return;
      line.removeEventListener("transitionend", release);
      if (lineWidth !== target) return;
      shell.style.minWidth = "";
      fit();
    });
  }
  lineWidth = target;
}

function currentLine() {
  const lyrics = state.lyrics;
  if (!lyrics || lyrics.track_id !== state.playback?.track_id || !lyrics.synced) return "";
  const t = mediaPosition() + state.nudge - (lyrics.file_offset_ms || 0);
  let text = "";
  for (const line of lyrics.lines) {
    if (line.at_ms <= t) text = line.text;
    else break;
  }
  return text;
}

let heardAt = 0;

let movedAt = 0;

let outputPeak = 0;

function transportPlaying() {
  const play = state.playback;
  const hasTrack = play && play.status === "track";
  if (!hasTrack) return false;
  if (anchor.playing) movedAt = performance.now();
  if (Math.max(0, ...waveShown) > 0.08 || outputPeak > 0.015) heardAt = performance.now();
  const recent = performance.now() - Math.max(heardAt, movedAt) < 700;
  return anchor.playing || recent;
}

function paintTransport() {
  const playing = transportPlaying();
  pill.classList.toggle("playing", playing);
  if (ui.toggle) ui.toggle.classList.toggle("is-playing", playing);
}

function paintTitle(text) {
  const next = text || "";
  if (ui.title.dataset.full === next) return;
  ui.title.dataset.full = next;
  ui.title.dataset.fit = "";
  ui.titleText.textContent = next;
  requestAnimationFrame(fitTitle);
}

function fitTitle() {
  const text = ui.title.dataset.full || "";
  const box = ui.title.clientWidth;
  if (!text || box < 8) return;
  ui.titleText.textContent = text;
  const overflow = ui.titleText.scrollWidth > box + 1;
  const key = `${overflow ? "run" : "still"}:${text}`;
  if (ui.title.dataset.fit === key) return;
  ui.title.dataset.fit = key;
  const clone = ui.title.querySelector("[data-clone]");
  if (clone) clone.remove();
  ui.title.classList.remove("marquee");
  if (!overflow) return;
  const copy = ui.titleText.cloneNode(true);
  copy.removeAttribute("id");
  copy.dataset.clone = "1";
  copy.setAttribute("aria-hidden", "true");
  ui.titleText.parentElement.append(copy);
  ui.title.style.setProperty("--marquee", `${Math.max(12, Math.round(text.length * 0.32))}s`);
  ui.title.classList.add("marquee");
}

function paintPlayback() {
  const play = state.playback;
  const hasTrack = play && play.status === "track";
  paintTransport();
  if (!hasTrack) {
    paintTitle(play?.status === "connecting" ? "Đang nối" : "");
    ui.subtitle.textContent = play?.status === "connecting" ? (play?.message || "") : "";
    ui.note.textContent = "";
    paintArt();
    paintIdle();
    return;
  }
  paintTitle(play.title || "Không rõ tên");
  const line = currentLine();
  ui.subtitle.textContent = !state.expanded && line ? line : (play.artist || "");
  ui.note.textContent = "";
  paintArt();
  paintIdle();
}

const scrub = { active: false, position: 0, target: -1, holdUntil: 0, raf: 0 };

function mediaPosition() {
  if (scrub.active) return scrub.position;
  return positionNow();
}

function paintScrubUi() {
  const play = state.playback;
  const dur = play?.duration_ms || 0;
  const pos = scrub.position;
  ui.elapsed.textContent = clock(pos);
  ui.remain.textContent = dur ? `−${clock(Math.max(0, dur - pos))}` : "−0:00";
  ui.fill.style.width = dur ? `${Math.min(100, (pos / dur) * 100)}%` : "0%";
}

function paintTimes() {
  const play = state.playback;
  if (scrub.active) {
    paintScrubUi();
    return;
  }
  paintIdle();
  if (!play || play.status !== "track") {
    ui.elapsed.textContent = "0:00";
    ui.remain.textContent = "−0:00";
    ui.fill.style.width = "0%";
    return;
  }
  const dur = play.duration_ms || 0;
  const pos = mediaPosition();
  ui.elapsed.textContent = clock(pos);
  ui.remain.textContent = dur ? `−${clock(Math.max(0, dur - pos))}` : "−0:00";
  ui.fill.style.width = dur ? `${Math.min(100, (pos / dur) * 100)}%` : "0%";
  if (!state.expanded && state.tab === "media") {
    const line = currentLine();
    if (line) ui.subtitle.textContent = line;
  }
  paintLyricMark();
}

function scrubPosition(clientX) {
  const play = state.playback;
  const dur = play?.duration_ms || 0;
  if (!play || play.status !== "track" || !dur) return 0;
  const rect = ui.bar.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
  return Math.round(ratio * dur);
}

function seekTo(positionMs) {
  const play = state.playback;
  const dur = play?.duration_ms || 0;
  const next = Math.max(0, Math.min(dur || positionMs, positionMs));
  scrub.position = next;
  scrub.target = next;
  scrub.holdUntil = performance.now() + 1800;
  anchor.position = next;
  anchor.at = performance.now();
  if (state.playback) state.playback.position_ms = next;
  state.lyricIndex = -2;
  paintScrubUi();
  invoke("seek_media", { positionMs: next })
    .then(() => {
      scrub.holdUntil = Math.max(scrub.holdUntil, performance.now() + 900);
      anchor.position = next;
      anchor.at = performance.now();
    })
    .catch((err) => {
      scrub.target = -1;
      showMediaError(err);
    });
}

function applyHit(hit, index) {
  const trackId = state.playback?.track_id || "";
  state.hitIndex = index;
  state.lyrics = {
    track_id: trackId,
    source: hit.source,
    synced: hit.synced,
    instrumental: hit.instrumental,
    file_offset_ms: hit.file_offset_ms || 0,
    lines: hit.lines || [],
  };
  state.lyricIndex = -2;
  state.lyricTrack = "";
  paintPlayback();
  ensureLyrics();
  setPicking(false);
}

function setPicking(on) {
  morph(() => {
    state.picking = on;
    if (ui.lyricPick) ui.lyricPick.setAttribute("aria-pressed", on ? "true" : "false");
    if (ui.lyricSearch) ui.lyricSearch.hidden = !on;
    if (ui.lyricStage) ui.lyricStage.hidden = on;
    paintHits();
  });
}

function paintHits() {
  const box = ui.lyricHits;
  box.hidden = !state.picking;
  box.replaceChildren();
  if (!state.picking) return;
  if (!state.hits.length) {
    const empty = document.createElement("p");
    empty.className = "note";
    empty.textContent = "Chưa có bản lời nào.";
    box.append(empty);
    return;
  }
  state.hits.forEach((hit, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "lyric-hit";
    if (index === state.hitIndex) button.classList.add("on");
    const copy = document.createElement("span");
    copy.className = "hit-copy";
    const title = document.createElement("strong");
    title.textContent = hit.title || "Không rõ tên";
    const artist = document.createElement("em");
    artist.textContent = hit.artist || "";
    copy.append(title, artist);
    const side = document.createElement("span");
    side.className = "hit-side";
    if (hit.synced) {
      const badge = document.createElement("span");
      badge.className = "sync-badge";
      badge.textContent = "SYNC";
      side.append(badge);
    }
    if (hit.duration_ms) {
      const time = document.createElement("span");
      time.className = "hit-time";
      time.textContent = clock(hit.duration_ms);
      side.append(time);
    }
    button.append(copy, side);
    button.addEventListener("click", () => applyHit(hit, index));
    box.append(button);
  });
}

function ensureLyrics() {
  const lyrics = state.lyrics;
  const id = state.playback?.track_id || "";
  if (!lyrics || lyrics.track_id !== id) {
    ui.lyricList.replaceChildren();
    state.lyricNodes = [];
    state.lyricIndex = -2;
    ui.lyricSource.textContent = id ? "Đang tìm lời…" : "";
    return;
  }
  if (lyrics.instrumental) {
    ui.lyricList.replaceChildren();
    state.lyricNodes = [];
    ui.lyricSource.textContent = "Bản nhạc không lời.";
    return;
  }
  if (!lyrics.lines.length) {
    ui.lyricList.replaceChildren();
    state.lyricNodes = [];
    ui.lyricSource.textContent = "Chưa tìm thấy lời.";
    return;
  }
  if (state.lyricTrack !== lyrics.track_id || state.lyricNodes.length !== lyrics.lines.length) {
    ui.lyricList.replaceChildren();
    state.lyricNodes = lyrics.lines.map((line) => {
      const p = document.createElement("p");
      p.textContent = line.text;
      ui.lyricList.append(p);
      return p;
    });
    state.lyricTrack = lyrics.track_id;
    state.lyricIndex = -2;
    ui.lyricSource.textContent = "";
  }
}

function centerLyricLine(node) {
  const stage = ui.lyricStage;
  const list = ui.lyricList;
  if (!stage || !list || !node) return;
  const mid = stage.clientHeight / 2;
  const y = node.offsetTop + node.offsetHeight / 2;
  list.style.transform = `translateY(${Math.round(mid - y)}px)`;
}

function paintLyricMark() {
  if (!state.expanded) {
    if (ui.lyricList) ui.lyricList.style.transform = "";
    return;
  }
  ensureLyrics();
  const lyrics = state.lyrics;
  if (!lyrics || !state.lyricNodes.length || lyrics.track_id !== state.playback?.track_id) return;
  const t = mediaPosition() + state.nudge - (lyrics.file_offset_ms || 0);
  let index = -1;
  lyrics.lines.forEach((line, i) => {
    if (line.at_ms <= t) index = i;
  });
  if (index < 0) index = 0;
  const changed = index !== state.lyricIndex;
  state.lyricIndex = index;
  state.lyricNodes.forEach((node, i) => {
    const away = Math.abs(i - index);
    node.classList.toggle("now", away === 0);
    node.style.opacity = String(away === 0 ? 1 : Math.max(0.22, 0.55 - away * 0.14));
    node.style.filter = "none";
  });
  const current = state.lyricNodes[index];
  if (!current) return;
  if (changed) {
    requestAnimationFrame(() => centerLyricLine(current));
  } else {
    centerLyricLine(current);
  }
}

function paintFocus() {
  const left = focusLeft();
  ui.clock.textContent = clock(left);
  ui.focusTab.textContent = state.focus.running || state.focus.paused ? `Focus ${clock(left)}` : "Focus";
  if (state.focus.running) ui.focusLabel.textContent = "Tạm dừng";
  else if (state.focus.paused && left > 0) ui.focusLabel.textContent = "Tiếp tục";
  else ui.focusLabel.textContent = "Bắt đầu";
  ui.focusNote.textContent = `Focus · ${Math.min(4, state.focus.sessions)}/4`;
  document.querySelectorAll(".presets button[data-minutes]").forEach((button) => {
    button.setAttribute("aria-pressed", Number(button.dataset.minutes) === state.focus.minutes ? "true" : "false");
  });
  if (ui.focusSound) ui.focusSound.setAttribute("aria-pressed", state.focus.chime ? "true" : "false");
}

function setFocusMinutes(minutes) {
  const next = Math.max(5, Math.min(180, minutes));
  state.focus.minutes = next;
  state.focus.running = false;
  state.focus.paused = false;
  state.focus.left = next * 60_000;
  invoke("stay_awake", { on: false }).catch(() => {});
  paintFocus();
}

function focusChime() {
  if (!state.focus.chime) return;
  const ctx = new AudioContext();
  const osc = ctx.createOscillator();
  const gain = ctx.createGain();
  osc.frequency.value = 880;
  gain.gain.value = 0.04;
  osc.connect(gain).connect(ctx.destination);
  osc.start();
  gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.35);
  osc.stop(ctx.currentTime + 0.4);
}

function focusLeft() {
  if (state.focus.running) return Math.max(0, state.focus.endsAt - Date.now());
  return state.focus.left;
}

function paintBattery() {
  const bat = state.battery;
  const power = document.getElementById("idle-power");
  const powerText = document.getElementById("idle-power-text");
  if (!bat || !bat.present) {
    ui.battery.hidden = true;
    if (power) power.hidden = true;
    return;
  }
  ui.battery.hidden = false;
  ui.battery.textContent = `${bat.charging ? "⚡ " : ""}${bat.percent}%`;
  if (power && powerText) {
    power.hidden = false;
    power.classList.toggle("charging", !!bat.charging);
    powerText.textContent = `${bat.percent}%`;
  }
}

function visibleClips() {
  const q = state.query.trim().toLowerCase();
  return state.clips.filter((item) => {
    if (state.filter === "link" && item.kind !== "link") return false;
    if (state.filter === "image" && item.kind !== "image") return false;
    if (!q) return true;
    return item.text.toLowerCase().includes(q);
  });
}

function paintClips() {
  const count = state.clips.length;
  ui.clipCount.hidden = count === 0;
  ui.clipCount.textContent = String(count);
  const items = visibleClips();
  ui.clipList.replaceChildren();
  if (!items.length) {
    const p = document.createElement("p");
    p.className = "empty";
    p.textContent = state.clips.length
      ? "Không khớp bộ lọc."
      : "Copy chữ, link, hoặc ảnh. Mục vừa copy hiện ở đây, chỉ trong lúc notch đang chạy.";
    ui.clipList.append(p);
    return;
  }
  for (const item of items) {
    const row = document.createElement("article");
    row.className = "clip";
    if (item.image) {
      const img = document.createElement("img");
      img.className = "thumb";
      img.alt = "";
      img.src = item.image;
      row.append(img);
    } else {
      const mark = document.createElement("div");
      mark.className = "thumb";
      mark.textContent = item.kind === "link" ? "↗" : "Aa";
      mark.style.display = "grid";
      mark.style.placeItems = "center";
      mark.style.fontSize = "12px";
      row.append(mark);
    }
    const copy = document.createElement("div");
    copy.className = "clip-copy";
    const strong = document.createElement("strong");
    strong.textContent = item.text;
    const meta = document.createElement("span");
    const kind = item.kind === "link" ? "Link" : item.kind === "image" ? "Ảnh" : "Chữ";
    meta.textContent = `${kind} · ${item.ago}`;
    copy.append(strong, meta);
    const actions = document.createElement("div");
    actions.className = "clip-actions";
    const again = document.createElement("button");
    again.className = "icon";
    again.type = "button";
    again.setAttribute("aria-label", "Copy lại");
    again.textContent = "⧉";
    again.addEventListener("click", () => invoke("copy_clip", { id: item.id }).catch(showMediaError));
    const drop = document.createElement("button");
    drop.className = "icon";
    drop.type = "button";
    drop.setAttribute("aria-label", "Bỏ");
    drop.textContent = "×";
    drop.addEventListener("click", () => invoke("dismiss_clip", { id: item.id }));
    actions.append(again, drop);
    row.append(copy, actions);
    ui.clipList.append(row);
  }
}

function showMediaError(err) {
  ui.note.textContent = String(err?.message || err || "Không điều khiển được máy phát.");
}

let closeTimer = 0;
let bloomToken = 0;
const BLOOM = "560ms cubic-bezier(0.16, 1, 0.3, 1)";

function unlockPill() {
  pill.style.width = "";
  pill.style.height = "";
  pill.style.transition = "";
}

function morph(apply) {
  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const fromW = pill.offsetWidth;
  const fromH = pill.offsetHeight;
  unlockPill();
  apply();
  const toW = pill.offsetWidth;
  const toH = pill.offsetHeight;
  if (reduce || (Math.abs(toW - fromW) < 2 && Math.abs(toH - fromH) < 2)) {
    pill.classList.remove("closing");
    fit();
    return;
  }
  const token = ++bloomToken;
  pill.style.transition = "none";
  pill.style.width = fromW + "px";
  pill.style.height = fromH + "px";
  void pill.offsetWidth;
  pill.style.transition = `width ${BLOOM}, height ${BLOOM}, border-radius ${BLOOM}`;
  pill.style.width = toW + "px";
  pill.style.height = toH + "px";
  let settled = false;
  const finish = () => {
    if (settled || token !== bloomToken) return;
    settled = true;
    unlockPill();
    pill.classList.remove("closing");
    fit();
  };
  pill.addEventListener("transitionend", (event) => {
    if (event.target !== pill) return;
    if (event.propertyName !== "width" && event.propertyName !== "height") return;
    finish();
  });
  setTimeout(finish, 640);
}

function setHovered(on) {
  if (on) shell.style.minWidth = "";
  morph(() => {
    if (!on && state.expanded) {
      state.expanded = false;
      applyChrome();
    }
    pill.classList.toggle("open", on);
    if (on) pill.classList.remove("closing");
    else pill.classList.add("closing");
  });
}
shell.addEventListener("pointerenter", () => {
  clearTimeout(closeTimer);
  setHovered(true);
});
shell.addEventListener("pointerleave", () => {
  clearTimeout(closeTimer);
  closeTimer = setTimeout(() => setHovered(false), 240);
});

let fitQueued = false;
function fit() {
  if (fitQueued) return;
  fitQueued = true;
  requestAnimationFrame(() => {
    fitQueued = false;
    invoke("fit_notch", {
      width: Math.ceil(shell.offsetWidth),
      height: Math.ceil(shell.offsetHeight),
    }).catch(() => {});
  });
}

document.getElementById("tab-media").addEventListener("click", () => showTab("media"));
document.getElementById("tab-focus").addEventListener("click", () => showTab("focus"));
document.getElementById("tab-clip").addEventListener("click", () => showTab("clip"));
ui.collapse.addEventListener("click", () => {
  morph(() => {
    state.expanded = false;
    applyChrome();
  });
});
document.getElementById("expand").addEventListener("click", () => {
  morph(() => {
    state.expanded = !state.expanded;
    state.lyricIndex = -2;
    applyChrome();
    ensureLyrics();
  });
});
document.getElementById("prev").addEventListener("click", () => invoke("media_action", { action: "previous" }).catch(showMediaError));
document.getElementById("next").addEventListener("click", () => invoke("media_action", { action: "next" }).catch(showMediaError));
document.getElementById("toggle").addEventListener("click", () => invoke("media_action", { action: "toggle" }).catch(showMediaError));

ui.bar.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  if (!state.playback || state.playback.status !== "track" || !state.playback.duration_ms) return;
  event.preventDefault();
  scrub.active = true;
  scrub.target = -1;
  scrub.position = scrubPosition(event.clientX);
  ui.bar.classList.add("scrubbing");
  ui.bar.setPointerCapture(event.pointerId);
  paintScrubUi();
});
ui.bar.addEventListener("pointermove", (event) => {
  if (!scrub.active) return;
  scrub.position = scrubPosition(event.clientX);
  if (scrub.raf) return;
  scrub.raf = requestAnimationFrame(() => {
    scrub.raf = 0;
    if (scrub.active) paintScrubUi();
  });
});
ui.bar.addEventListener("pointerup", (event) => {
  if (!scrub.active) return;
  scrub.active = false;
  if (scrub.raf) {
    cancelAnimationFrame(scrub.raf);
    scrub.raf = 0;
  }
  ui.bar.classList.remove("scrubbing");
  seekTo(scrubPosition(event.clientX));
});
ui.bar.addEventListener("pointercancel", () => {
  scrub.active = false;
  if (scrub.raf) {
    cancelAnimationFrame(scrub.raf);
    scrub.raf = 0;
  }
  ui.bar.classList.remove("scrubbing");
});

const volRow = document.getElementById("vol-row");
const volInput = document.getElementById("vol");
const volBtn = document.getElementById("vol-btn");
const volOn = document.getElementById("vol-on");
const volOff = document.getElementById("vol-off");

function paintVolume(level, muted) {
  const percent = Math.round(Math.max(0, Math.min(1, level)) * 100);
  volInput.value = String(percent);
  const silent = muted || percent === 0;
  volOn.hidden = silent;
  volOff.hidden = !silent;
  volBtn.setAttribute("aria-pressed", volRow.hidden ? "false" : "true");
}

function readVolume() {
  invoke("volume").then((state) => paintVolume(state.level, state.muted)).catch(showMediaError);
}

function writeVolume(level, muted) {
  paintVolume(level, muted);
  invoke("set_volume", { level, muted }).then((state) => paintVolume(state.level, state.muted)).catch(showMediaError);
}

volBtn.addEventListener("click", () => {
  morph(() => {
    volRow.hidden = !volRow.hidden;
    pill.classList.toggle("volume-open", !volRow.hidden);
    if (!volRow.hidden) readVolume();
  });
});
volBtn.addEventListener("wheel", (event) => {
  event.preventDefault();
  const current = Number(volInput.value) / 100;
  const next = Math.max(0, Math.min(1, current + (event.deltaY < 0 ? 0.05 : -0.05)));
  writeVolume(next, next === 0);
}, { passive: false });
volInput.addEventListener("input", () => {
  const level = Number(volInput.value) / 100;
  writeVolume(level, level === 0);
});

ui.lyricPick.addEventListener("click", () => setPicking(!state.picking));
document.getElementById("lyric-search").addEventListener("submit", (event) => {
  event.preventDefault();
  const query = ui.lyricQuery.value.trim();
  if (!query) return;
  ui.lyricSource.textContent = "Đang tìm lời…";
  invoke("search_lyrics", { query }).catch(() => {
    ui.lyricSource.textContent = "Chưa tìm thấy lời.";
  });
});

document.querySelectorAll(".presets button[data-minutes]").forEach((button) => {
  button.addEventListener("click", () => setFocusMinutes(Number(button.dataset.minutes)));
});
document.getElementById("focus-minus").addEventListener("click", () => setFocusMinutes(state.focus.minutes - 5));
document.getElementById("focus-plus").addEventListener("click", () => setFocusMinutes(state.focus.minutes + 5));
ui.focusSound.addEventListener("click", () => {
  state.focus.chime = !state.focus.chime;
  paintFocus();
});

ui.focusToggle.addEventListener("click", () => {
  if (state.focus.running) {
    state.focus.left = focusLeft();
    state.focus.running = false;
    state.focus.paused = state.focus.left > 0;
    invoke("stay_awake", { on: false }).catch(() => {});
  } else if (focusLeft() <= 0) {
    state.focus.left = state.focus.minutes * 60_000;
    state.focus.endsAt = Date.now() + state.focus.left;
    state.focus.running = true;
    state.focus.paused = false;
    invoke("stay_awake", { on: true }).catch(() => {});
  } else {
    state.focus.endsAt = Date.now() + state.focus.left;
    state.focus.running = true;
    state.focus.paused = false;
    invoke("stay_awake", { on: true }).catch(() => {});
  }
  paintFocus();
});

document.getElementById("focus-reset").addEventListener("click", () => {
  state.focus.running = false;
  state.focus.paused = false;
  state.focus.left = state.focus.minutes * 60_000;
  invoke("stay_awake", { on: false }).catch(() => {});
  paintFocus();
});

ui.clipSearch.addEventListener("input", () => {
  state.query = ui.clipSearch.value;
  paintClips();
});
document.querySelectorAll(".filters button[data-filter]").forEach((button) => {
  button.addEventListener("click", () => {
    state.filter = button.dataset.filter;
    document.querySelectorAll(".filters button[data-filter]").forEach((other) => {
      other.setAttribute("aria-pressed", other === button ? "true" : "false");
    });
    paintClips();
  });
});
document.getElementById("clip-clear").addEventListener("click", () => invoke("clear_clips"));

window.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && state.expanded) {
    morph(() => {
      state.expanded = false;
      applyChrome();
    });
  }
});

listen("playback", (event) => {
  const next = event.payload;
  if (next.track_id !== state.playback?.track_id) {
    state.nudge = 0;
    state.lyrics = null;
    state.hits = [];
    state.hitIndex = 0;
    state.picking = false;
    if (ui.lyricPick) ui.lyricPick.setAttribute("aria-pressed", "false");
    if (ui.lyricSearch) ui.lyricSearch.hidden = true;
    if (ui.lyricStage) ui.lyricStage.hidden = false;
    state.lyricTrack = "";
    state.lyricIndex = -2;
    if (ui.lyricHits) paintHits();
    if (ui.lyricQuery && next.title) {
      ui.lyricQuery.value = [next.title, next.artist].filter(Boolean).join(" · ");
    }
    if (state.artId && state.artId !== next.track_id) setArtwork("", "", "", "");
  }
  const previous = state.playback?.position_ms || 0;
  const moving = next.status === "track" && next.position_ms > previous + 120;
  if (scrub.active) {
    state.playback = { ...next, position_ms: scrub.position };
    anchor.duration = next.duration_ms || 0;
    paintPlayback();
    paintScrubUi();
    return;
  }
  if (scrub.target >= 0 && performance.now() < scrub.holdUntil) {
    const reported = next.position_ms || 0;
    if (Math.abs(reported - scrub.target) >= 1500) {
      state.playback = { ...next, position_ms: Math.round(positionNow()) };
      anchor.duration = next.duration_ms || 0;
      anchor.playing = Boolean(next.playing) || moving;
      paintPlayback();
      paintTimes();
      return;
    }
    scrub.target = -1;
  }
  state.playback = next;
  anchor.position = next.position_ms || 0;
  anchor.duration = next.duration_ms || 0;
  anchor.playing = Boolean(next.playing) || moving;
  anchor.at = performance.now();
  paintPlayback();
  paintTimes();
});

listen("artwork", (event) => {
  const art = event.payload;
  if (!state.playback?.track_id || art.track_id === state.playback.track_id) {
    setArtwork(art.track_id, art.data_url, art.accent, art.surface);
  }
});

listen("lyrics", (event) => {
  const payload = event.payload;
  if (!payload.track_id && state.playback?.track_id) payload.track_id = state.playback.track_id;
  if (payload.track_id && state.playback?.track_id && payload.track_id !== state.playback.track_id) return;
  state.lyrics = payload;
  state.lyricIndex = -2;
  paintPlayback();
  ensureLyrics();
});

listen("lyric-hits", (event) => {
  const payload = event.payload || {};
  if (payload.track_id && state.playback?.track_id && payload.track_id !== state.playback.track_id) return;
  if (!state.picking) {
    state.hits = payload.hits || [];
    state.hitIndex = 0;
    paintHits();
    if (!state.hits.length) ui.lyricSource.textContent = "Chưa tìm thấy lời.";
    return;
  }
  morph(() => {
    state.hits = payload.hits || [];
    state.hitIndex = 0;
    paintHits();
    if (!state.hits.length) ui.lyricSource.textContent = "Chưa tìm thấy lời.";
  });
});

listen("clips", (event) => {
  state.clips = event.payload || [];
  paintClips();
});

const wave = [0, 0, 0, 0];
const waveShown = [0, 0, 0, 0];
listen("wave", (event) => {
  const next = event.payload;
  const bars = Array.isArray(next) ? next : next && next.bars;
  if (!bars) return;
  for (let i = 0; i < 4; i++) wave[i] = Number(bars[i]) || 0;
  outputPeak = Number(bars[4]) || 0;
});

function paintWave() {
  for (let i = 0; i < 4; i++) {
    const target = wave[i];
    const follow = target > waveShown[i] ? 0.72 : 0.28;
    waveShown[i] += (target - waveShown[i]) * follow;
  }
  document.querySelectorAll(".eq").forEach((eq) => {
    const room = eq.parentElement && eq.parentElement.classList.contains("idle") ? 16 : 18;
    const spans = eq.children;
    for (let i = 0; i < 4 && spans[i]; i++) {
      const px = Math.max(2, Math.round(2 + waveShown[i] * (room - 2)));
      spans[i].style.height = px + "px";
    }
  });
}

function tick() {
  paintTimes();
  paintWave();
  paintTransport();
  const left = focusLeft();
  if (state.focus.running && left <= 0) {
    state.focus.running = false;
    state.focus.paused = false;
    state.focus.left = 0;
    state.focus.sessions = Math.min(4, state.focus.sessions + 1);
    focusChime();
    invoke("stay_awake", { on: false }).catch(() => {});
  }
  if (state.tab === "focus" || state.focus.running || state.focus.paused) paintFocus();
  requestAnimationFrame(tick);
}

invoke("battery").then((bat) => {
  state.battery = bat;
  paintBattery();
}).catch(() => {});
setInterval(() => {
  invoke("battery").then((bat) => {
    state.battery = bat;
    paintBattery();
  }).catch(() => {});
}, 60_000);

applyChrome();
paintPlayback();
paintFocus();
paintClips();
requestAnimationFrame(tick);
new ResizeObserver(() => fit()).observe(shell);
new ResizeObserver(() => fitTitle()).observe(document.querySelector(".titles"));
fit();
