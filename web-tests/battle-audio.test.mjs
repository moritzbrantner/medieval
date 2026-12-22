import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

import {
  AUDIO_CATEGORIES,
  BATTLE_MUSIC,
  BATTLE_SOUNDS,
  MUSIC_DEESCALATION_MS,
  createBattleAudio,
} from "../web/battle-audio.js";

const audioRust = await readFile(
  new URL("../crates/medieval-renderer/src/audio.rs", import.meta.url),
  "utf8",
);
const musicRust = await readFile(
  new URL("../crates/medieval-renderer/src/music.rs", import.meta.url),
  "utf8",
);

function param(value = 0) {
  return {
    value,
    setTargetAtTime(target) {
      this.value = target;
    },
  };
}

class FakeAudioContext {
  constructor() {
    this.state = "running";
    this.currentTime = 0;
    this.destination = {};
    this.started = [];
    this.stopped = [];
  }

  createGain() {
    return { gain: param(1), connect: (node) => node };
  }

  createStereoPanner() {
    return { pan: param(0), connect: (node) => node };
  }

  createBuffer(_channels, length, sampleRate) {
    const data = new Float32Array(length);
    return { duration: length / sampleRate, getChannelData: () => data };
  }

  createBufferSource() {
    const context = this;
    return {
      playbackRate: param(1),
      connect: (node) => node,
      start() {
        context.started.push(this);
      },
      stop() {
        context.stopped.push(this);
      },
    };
  }

  resume() {
    this.state = "running";
  }
}

function harness() {
  let context;
  let time = 0;
  const audio = createBattleAudio({
    AudioContextClass: class extends FakeAudioContext {
      constructor() {
        super();
        context = this;
      }
    },
    now: () => time,
  });
  assert.equal(audio.unlock(), true);
  return {
    audio,
    context: () => context,
    advance: (ms) => {
      time += ms;
    },
  };
}

const wind = { id: 1, sound: "wind", category: "ambience", looping: true, gain: 0.45, pan: 0 };
const march = { id: 2, sound: "march", category: "effects", looping: true, gain: 0.3, pan: -0.5 };
const volley = { id: 3, sound: "volley", category: "effects", looping: false, gain: 0.6, pan: 0.2 };

test("every Rust battle sound has a synthesized recipe", () => {
  const variants = [...audioRust.matchAll(/^ {4}([A-Z][A-Za-z]+),$/gm)].map(([, name]) => name);
  const sounds = variants
    .map((name) => name[0].toLowerCase() + name.slice(1))
    .filter((name) => !AUDIO_CATEGORIES.includes(name));
  assert.deepEqual([...sounds].sort(), [...BATTLE_SOUNDS].sort());
});

test("beds follow their ids and one-shots fire once", () => {
  const { audio, context } = harness();
  audio.update({ voices: [wind, march, volley] });
  assert.equal(context().started.length, 3);
  assert.equal(audio.activeLoops, 2);

  audio.update(JSON.stringify({ voices: [wind, march, volley] }));
  assert.equal(context().started.length, 3, "a present one-shot does not replay");

  audio.update({ voices: [wind] });
  assert.equal(audio.activeLoops, 1);
  assert.equal(context().stopped.length, 1, "the march bed fades out");

  audio.silence();
  assert.equal(audio.activeLoops, 0);
});

test("every Rust music intensity has a synthesized bed in escalation order", () => {
  const block = musicRust.match(/pub enum BattleMusic \{([\s\S]*?)\n\}/)[1];
  const variants = [...block.matchAll(/^ {4}([A-Z][A-Za-z]+),$/gm)].map(
    ([, name]) => name[0].toLowerCase() + name.slice(1),
  );
  assert.deepEqual(variants, [...BATTLE_MUSIC]);
});

test("music escalates at once, holds before calming and stops independently", () => {
  const { audio, context, advance } = harness();
  const frame = (music) => ({ voices: [wind], music });

  audio.update(frame("prelude"));
  assert.equal(audio.musicIntensity, "prelude");
  audio.update(frame("engaged"));
  assert.equal(audio.musicIntensity, "engaged", "escalation does not wait");
  assert.equal(context().stopped.length, 1, "the prelude crossfades out");

  audio.update(frame("advance"));
  advance(MUSIC_DEESCALATION_MS - 1);
  audio.update(frame("advance"));
  assert.equal(audio.musicIntensity, "engaged", "a brief lull keeps the music");
  audio.update(frame("engaged"));
  advance(2);
  audio.update(frame("advance"));
  assert.equal(audio.musicIntensity, "engaged", "returning to the intensity resets the hold");
  advance(MUSIC_DEESCALATION_MS);
  audio.update(frame("advance"));
  assert.equal(audio.musicIntensity, "advance");

  audio.update(frame("aftermath"));
  assert.equal(audio.musicIntensity, "aftermath", "the battle's end switches at once");

  audio.setMusicEnabled(false);
  assert.equal(audio.musicIntensity, null);
  audio.update(frame("decisive"));
  assert.equal(audio.musicIntensity, null, "disabled music stays silent");
  assert.equal(audio.activeLoops, 1, "effects and ambience keep playing");
  audio.setMusicEnabled(true);
  audio.update(frame("decisive"));
  assert.equal(audio.musicIntensity, "decisive");
  audio.silence();
  assert.equal(audio.musicIntensity, null);
});

test("volume categories, mute and missing audio stay presentation-only", () => {
  const { audio } = harness();
  assert.deepEqual(AUDIO_CATEGORIES, ["ambience", "effects", "music", "interface"]);
  audio.setVolume("effects", 0.25);
  audio.setVolume("master", 2);
  assert.equal(audio.volume("effects"), 0.25);
  assert.equal(audio.volume("master"), 1);
  assert.throws(() => audio.setVolume("voices", 1), /unknown audio category/);
  audio.setMuted(true);
  assert.equal(audio.muted, true);

  const silent = createBattleAudio({ AudioContextClass: undefined });
  assert.equal(silent.unlock(), false);
  silent.update({ voices: [wind, volley] });
  silent.update("not json");
  assert.equal(silent.activeLoops, 0);
});

test("sandbox and desktop play Rust-projected audio without gating the battle", async () => {
  const [sandbox, launcher, html, wasm, native] = await Promise.all(
    ["web/battle-sandbox.js", "web/native-battle.js", "web/battle.html", "web-battle-wasm/src/lib.rs", "src-tauri/src/native_battle.rs"].map(
      (path) => readFile(new URL(`../${path}`, import.meta.url), "utf8"),
    ),
  );
  assert.match(sandbox, /battleAudio\.update\(battle_sandbox_audio_frame\(\)\)/);
  assert.match(html, /id="battle-sound"[^>]*aria-pressed="true"/);
  assert.match(html, /id="battle-music"[^>]*aria-pressed="true"/);
  assert.match(sandbox, /battleAudio\.setMusicEnabled\(!battleAudio\.musicEnabled\)/);
  assert.match(wasm, /BattleAudioFrame::project\(&sandbox\.snapshot\(\), !sandbox\.paused/);
  assert.match(launcher, /invoke\("native_battle_audio_frame"\)/);
  assert.match(native, /pub fn native_battle_audio_frame/);
});
