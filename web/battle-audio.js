// Battlefield audio player. Rust projects every frame's voices
// (`BattleAudioFrame`: ids, sounds, categories, gain and pan); this module only
// plays them through Web Audio. Sounds are synthesized procedurally into
// buffers, so no audio asset has to load. Any failure here means silence:
// nothing in this module reports back to the battle.

export const AUDIO_CATEGORIES = Object.freeze(["ambience", "effects", "music", "interface"]);

const SAMPLE_RATE = 22_050;
const SMOOTHING_SECONDS = 0.12;
const FADE_OUT_SECONDS = 0.35;
/// A one-shot id that leaves the frame may fire again after this long.
const ONE_SHOT_MEMORY_MS = 4_000;

function prng(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let value = state;
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return ((value ^ (value >>> 14)) >>> 0) / 4_294_967_296;
  };
}

function onePole(samples, cutoffHz) {
  const alpha = 1 - Math.exp((-2 * Math.PI * cutoffHz) / SAMPLE_RATE);
  let state = 0;
  for (let index = 0; index < samples.length; index += 1) {
    state += alpha * (samples[index] - state);
    samples[index] = state;
  }
  return samples;
}

function highPass(samples, cutoffHz) {
  const low = onePole(Float32Array.from(samples), cutoffHz);
  for (let index = 0; index < samples.length; index += 1) samples[index] -= low[index];
  return samples;
}

function noise(length, random) {
  const samples = new Float32Array(length);
  for (let index = 0; index < length; index += 1) samples[index] = random() * 2 - 1;
  return samples;
}

function normalize(samples, peak = 0.9) {
  let max = 0;
  for (const sample of samples) max = Math.max(max, Math.abs(sample));
  if (max > 0) for (let index = 0; index < samples.length; index += 1) samples[index] *= peak / max;
  return samples;
}

/// Adds a decaying burst of filtered noise starting at `start` seconds.
function addBurst(samples, random, { start, duration, cutoffHz, gain = 1, attack = 0.004 }) {
  const first = Math.floor(start * SAMPLE_RATE);
  const length = Math.floor(duration * SAMPLE_RATE);
  const burst = onePole(noise(length, random), cutoffHz);
  for (let index = 0; index < length; index += 1) {
    const time = index / SAMPLE_RATE;
    const envelope = Math.min(1, time / attack) * Math.exp((-5 * time) / duration);
    const target = (first + index) % samples.length;
    samples[target] += burst[index] * envelope * gain;
  }
}

/// Adds a metallic ring: inharmonic decaying partials.
function addRing(samples, random, { start, duration, baseHz, gain = 1 }) {
  const first = Math.floor(start * SAMPLE_RATE);
  const length = Math.floor(duration * SAMPLE_RATE);
  const partials = [1, 1.47, 2.09, 2.76].map((ratio) => baseHz * ratio * (0.97 + random() * 0.06));
  for (let index = 0; index < length; index += 1) {
    const time = index / SAMPLE_RATE;
    const envelope = Math.exp((-7 * time) / duration);
    let value = 0;
    partials.forEach((hz, order) => {
      value += Math.sin(2 * Math.PI * hz * time) / (order + 1.5);
    });
    const target = (first + index) % samples.length;
    samples[target] += value * envelope * gain;
  }
}

function addThump(samples, { start, duration, hz, gain = 1 }) {
  const first = Math.floor(start * SAMPLE_RATE);
  const length = Math.floor(duration * SAMPLE_RATE);
  for (let index = 0; index < length; index += 1) {
    const time = index / SAMPLE_RATE;
    const sweep = hz * (1 + 1.5 * Math.exp(-time * 30));
    const target = (first + index) % samples.length;
    samples[target] += Math.sin(2 * Math.PI * sweep * time) * Math.exp((-6 * time) / duration) * gain;
  }
}

/// Each recipe fills one mono buffer. Loops wrap their bursts around the end so
/// they repeat without a seam.
const RECIPES = {
  wind(random) {
    const samples = onePole(noise(SAMPLE_RATE * 4, random), 380);
    for (let index = 0; index < samples.length; index += 1) {
      const phase = (index / samples.length) * 2 * Math.PI;
      samples[index] *= 0.6 + 0.4 * Math.sin(phase) * Math.sin(phase * 3 + 1);
    }
    return normalize(samples, 0.7);
  },
  rain(random) {
    const samples = highPass(onePole(noise(SAMPLE_RATE * 2, random), 5_000), 900);
    for (let drop = 0; drop < 90; drop += 1) {
      addBurst(samples, random, { start: random() * 2, duration: 0.02, cutoffHz: 3_000, gain: 0.8 });
    }
    return normalize(samples, 0.6);
  },
  march(random) {
    const samples = new Float32Array(SAMPLE_RATE * 2);
    for (let step = 0; step < 8; step += 1) {
      for (let soldier = 0; soldier < 6; soldier += 1) {
        const start = step * 0.25 + random() * 0.05;
        addBurst(samples, random, { start, duration: 0.09, cutoffHz: 260, gain: 0.7 + random() * 0.3 });
      }
      if (random() < 0.5) addRing(samples, random, { start: step * 0.25 + random() * 0.2, duration: 0.08, baseHz: 2_300, gain: 0.05 });
    }
    return normalize(samples, 0.8);
  },
  gallop(random) {
    const samples = new Float32Array(SAMPLE_RATE * 2);
    for (let stride = 0; stride < 5; stride += 1) {
      [0, 0.09, 0.2].forEach((offset) => {
        for (let horse = 0; horse < 3; horse += 1) {
          const start = stride * 0.4 + offset + random() * 0.03;
          addThump(samples, { start, duration: 0.12, hz: 70 + random() * 30, gain: 0.6 });
          addBurst(samples, random, { start, duration: 0.07, cutoffHz: 500, gain: 0.4 });
        }
      });
    }
    return normalize(samples, 0.85);
  },
  melee(random) {
    const samples = onePole(noise(SAMPLE_RATE * 3, random), 300).map((value) => value * 0.3);
    for (let clash = 0; clash < 26; clash += 1) {
      const start = random() * 3;
      addRing(samples, random, { start, duration: 0.25 + random() * 0.2, baseHz: 1_400 + random() * 1_600, gain: 0.5 });
      addBurst(samples, random, { start, duration: 0.06, cutoffHz: 2_500, gain: 0.6 });
    }
    for (let blow = 0; blow < 14; blow += 1) {
      addThump(samples, { start: random() * 3, duration: 0.1, hz: 110 + random() * 60, gain: 0.4 });
    }
    return normalize(samples, 0.85);
  },
  rout(random) {
    const length = SAMPLE_RATE * 3;
    const samples = onePole(noise(length, random), 600).map((value) => value * 0.4);
    for (let voice = 0; voice < 7; voice += 1) {
      const start = random() * 3;
      const duration = 0.5 + random() * 0.6;
      const base = 170 + random() * 140;
      const first = Math.floor(start * SAMPLE_RATE);
      let phase = 0;
      for (let index = 0; index < duration * SAMPLE_RATE; index += 1) {
        const time = index / SAMPLE_RATE;
        const hz = base * (1 + 0.25 * Math.sin(time * 9) - 0.2 * (time / duration));
        phase += (2 * Math.PI * hz) / SAMPLE_RATE;
        const saw = ((phase / (2 * Math.PI)) % 1) * 2 - 1;
        const envelope = Math.sin((Math.PI * time) / duration) ** 2;
        samples[(first + index) % length] += saw * envelope * 0.35;
      }
    }
    return normalize(onePole(samples, 1_400), 0.8);
  },
  volley(random) {
    const length = Math.floor(SAMPLE_RATE * 0.9);
    const samples = noise(length, random);
    let low = 0;
    let band = 0;
    for (let index = 0; index < length; index += 1) {
      const time = index / SAMPLE_RATE;
      const cutoff = 3_200 - 2_400 * (time / 0.9);
      const alpha = 1 - Math.exp((-2 * Math.PI * cutoff) / SAMPLE_RATE);
      low += alpha * (samples[index] - low);
      band += 0.3 * (low - band);
      samples[index] = (low - band) * Math.sin((Math.PI * time) / 0.9) ** 1.5;
    }
    for (let bow = 0; bow < 10; bow += 1) {
      addRing(samples, random, { start: random() * 0.12, duration: 0.05, baseHz: 600 + random() * 300, gain: 0.08 });
    }
    return normalize(samples, 0.8);
  },
  arrowImpact(random) {
    const samples = new Float32Array(Math.floor(SAMPLE_RATE * 0.6));
    for (let arrow = 0; arrow < 40; arrow += 1) {
      const start = random() * 0.45;
      addBurst(samples, random, { start, duration: 0.025, cutoffHz: 1_800 + random() * 2_000, gain: 0.5 + random() * 0.5 });
      if (random() < 0.2) addRing(samples, random, { start, duration: 0.06, baseHz: 2_600, gain: 0.15 });
    }
    return normalize(samples, 0.75);
  },
  catapultLaunch(random) {
    const samples = new Float32Array(Math.floor(SAMPLE_RATE * 1.1));
    addThump(samples, { start: 0.18, duration: 0.5, hz: 55, gain: 1 });
    addBurst(samples, random, { start: 0, duration: 0.25, cutoffHz: 900, gain: 0.25 });
    addBurst(samples, random, { start: 0.18, duration: 0.6, cutoffHz: 400, gain: 0.5 });
    return normalize(samples, 0.9);
  },
  stoneImpact(random) {
    const samples = new Float32Array(Math.floor(SAMPLE_RATE * 1.4));
    addThump(samples, { start: 0, duration: 0.8, hz: 42, gain: 1 });
    addBurst(samples, random, { start: 0, duration: 1.1, cutoffHz: 220, gain: 1.2 });
    for (let debris = 0; debris < 12; debris += 1) {
      addBurst(samples, random, { start: 0.05 + random() * 0.6, duration: 0.05, cutoffHz: 1_500, gain: 0.25 });
    }
    return normalize(samples, 0.95);
  },
  chargeImpact(random) {
    const samples = new Float32Array(Math.floor(SAMPLE_RATE * 1.2));
    for (let rider = 0; rider < 8; rider += 1) {
      const start = random() * 0.25;
      addThump(samples, { start, duration: 0.25, hz: 60 + random() * 40, gain: 0.7 });
      addRing(samples, random, { start: start + 0.02, duration: 0.3, baseHz: 1_200 + random() * 1_400, gain: 0.35 });
    }
    addBurst(samples, random, { start: 0, duration: 0.9, cutoffHz: 350, gain: 0.8 });
    return normalize(samples, 0.95);
  },
};

export const BATTLE_SOUNDS = Object.freeze(Object.keys(RECIPES));

/// Creates the player. It stays silent until `unlock()` runs inside a user
/// gesture (browser autoplay policy) and whenever Web Audio is unavailable.
export function createBattleAudio({ AudioContextClass = globalThis.AudioContext ?? globalThis.webkitAudioContext } = {}) {
  let context = null;
  let master = null;
  let categories = new Map();
  let buffers = new Map();
  let muted = false;
  const volumes = new Map([["master", 0.8], ...AUDIO_CATEGORIES.map((category) => [category, 1])]);
  const loops = new Map();
  const firedOneShots = new Map();

  function quietly(operation) {
    try {
      return operation();
    } catch {
      return undefined;
    }
  }

  function masterGain() {
    return muted ? 0 : volumes.get("master");
  }

  function unlock() {
    return quietly(() => {
      if (!context) {
        if (!AudioContextClass) return false;
        context = new AudioContextClass();
        master = context.createGain();
        master.gain.value = masterGain();
        master.connect(context.destination);
        categories = new Map(
          AUDIO_CATEGORIES.map((category) => {
            const gain = context.createGain();
            gain.gain.value = volumes.get(category);
            gain.connect(master);
            return [category, gain];
          }),
        );
        buffers = new Map(
          Object.entries(RECIPES).map(([sound, recipe], index) => {
            const samples = recipe(prng(0x5eed + index * 7_919));
            const buffer = context.createBuffer(1, samples.length, SAMPLE_RATE);
            buffer.getChannelData(0).set(samples);
            return [sound, buffer];
          }),
        );
      }
      if (context.state === "suspended") context.resume();
      return true;
    });
  }

  function setVolume(category, value) {
    if (category !== "master" && !AUDIO_CATEGORIES.includes(category)) {
      throw new Error(`unknown audio category ${category}`);
    }
    const volume = Math.min(1, Math.max(0, Number(value)));
    if (!Number.isFinite(volume)) throw new Error("audio volume must be a number");
    volumes.set(category, volume);
    quietly(() => {
      const node = category === "master" ? master : categories.get(category);
      node?.gain.setTargetAtTime(category === "master" ? masterGain() : volume, context.currentTime, 0.05);
    });
  }

  function setMuted(value) {
    muted = Boolean(value);
    quietly(() => master?.gain.setTargetAtTime(masterGain(), context.currentTime, 0.05));
  }

  function startVoice(voice, loop) {
    const buffer = buffers.get(voice.sound);
    const output = categories.get(voice.category);
    if (!buffer || !output) return null;
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.loop = loop;
    const gain = context.createGain();
    const panner = context.createStereoPanner ? context.createStereoPanner() : null;
    gain.gain.value = loop ? 0 : voice.gain;
    source.connect(gain);
    if (panner) {
      panner.pan.value = voice.pan;
      gain.connect(panner).connect(output);
    } else {
      gain.connect(output);
    }
    // Loops start at a random offset so neighbouring beds do not phase.
    source.start(context.currentTime, loop ? Math.random() * buffer.duration : 0);
    if (!loop) source.playbackRate.value = 0.94 + Math.random() * 0.12;
    return { source, gain, panner };
  }

  function stopVoice(node) {
    quietly(() => {
      node.gain.gain.setTargetAtTime(0, context.currentTime, FADE_OUT_SECONDS / 3);
      node.source.stop(context.currentTime + FADE_OUT_SECONDS);
    });
  }

  /// Plays one Rust `BattleAudioFrame` (an object or its JSON).
  function update(frameOrJson) {
    quietly(() => {
      if (!context || context.state !== "running") return;
      const frame = typeof frameOrJson === "string" ? JSON.parse(frameOrJson) : frameOrJson;
      const voices = frame?.voices ?? [];
      const now = performance.now();
      const present = new Set();
      for (const voice of voices) {
        if (voice.looping) {
          present.add(voice.id);
          let node = loops.get(voice.id);
          if (!node) {
            node = startVoice(voice, true);
            if (!node) continue;
            loops.set(voice.id, node);
          }
          node.gain.gain.setTargetAtTime(voice.gain, context.currentTime, SMOOTHING_SECONDS);
          node.panner?.pan.setTargetAtTime(voice.pan, context.currentTime, SMOOTHING_SECONDS);
        } else {
          if (!firedOneShots.has(voice.id)) startVoice(voice, false);
          firedOneShots.set(voice.id, now);
        }
      }
      for (const [id, node] of loops) {
        if (!present.has(id)) {
          stopVoice(node);
          loops.delete(id);
        }
      }
      for (const [id, seen] of firedOneShots) {
        if (now - seen > ONE_SHOT_MEMORY_MS) firedOneShots.delete(id);
      }
    });
  }

  /// Fades every voice out, e.g. when the battle closes.
  function silence() {
    for (const node of loops.values()) stopVoice(node);
    loops.clear();
  }

  return {
    unlock,
    update,
    silence,
    setVolume,
    setMuted,
    get muted() {
      return muted;
    },
    volume(category) {
      return volumes.get(category);
    },
    get activeLoops() {
      return loops.size;
    },
  };
}
