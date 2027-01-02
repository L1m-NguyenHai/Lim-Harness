// Avatar panel: a VRM model that follows the chat. Built to ../panel.js (npm run build:avatar).
//
// It runs in the app's plugin panel sandbox (src-tauri/src/panels.rs): no network, no Tauri.
// Two uses, one pose code:
// - in its window the model lives: it blinks, speaks the text being written ("harness:turn")
//   and acts the cues the model wrote ("harness:cue");
// - for a chosen character the app loads this page out of sight and asks for each cue as a clip
//   ("harness:clip"), drawn frame by frame without a clock, to show next to the answers.
// The model file is the person's own pick ("harness:file"), or sample.vrm from this package.
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { VRMLoaderPlugin, VRMUtils } from "@pixiv/three-vrm";
import type { VRM, VRMHumanBoneName } from "@pixiv/three-vrm";
import { loaded, post, sendClip } from "../../../sdk/character/clip";
import type { ClipRequest } from "../../../sdk/character/clip";
import { drawMarks } from "../../../sdk/character/effects";
import type { Face } from "../../../sdk/character/effects";

type Message =
  | { type: "harness:hello"; theme: string; language?: string; file?: string; clips?: boolean }
  | { type: "harness:theme"; theme: string }
  | { type: "harness:turn"; phase: "start" | "delta" | "end"; text?: string }
  | { type: "harness:cue"; cue: string }
  | { type: "harness:file"; key: string; data: ArrayBuffer | null; error?: string }
  | ClipRequest;

const EMOTIONS = ["happy", "sad", "angry", "surprised", "relaxed"] as const;
type Emotion = (typeof EMOTIONS)[number];
const GESTURES = ["wave", "nod", "shake"] as const;
const VOWELS: Record<string, string> = { a: "aa", e: "ee", i: "ih", y: "ih", o: "oh", u: "ou" };
/** Seconds of one loop of body movement; clips are exactly one loop. */
const LOOP = 2;
const TAU = Math.PI * 2;

const TEXT = {
  vi: {
    pick: "Chọn mô hình VRM…", change: "Đổi mô hình", loading: "Đang nạp mô hình…",
    empty: "Chọn một mô hình VRM (.vrm) trên máy, ví dụ nhân vật tạo bằng VRoid Studio. Tệp chỉ được đọc trên máy này.",
    unreadable: "Không đọc được tệp này: cần một mô hình VRM (.vrm).", notVrm: "Tệp này không phải mô hình VRM.",
  },
  en: {
    pick: "Choose a VRM model…", change: "Change model", loading: "Loading the model…",
    empty: "Choose a VRM model (.vrm) on this computer, for example a character made with VRoid Studio. The file is only read on this computer.",
    unreadable: "This file cannot be read: a VRM model (.vrm) is needed.", notVrm: "This file is not a VRM model.",
  },
};
let text = TEXT.vi;

const canvas = document.getElementById("stage") as HTMLCanvasElement;
const marks = (document.getElementById("marks") as HTMLCanvasElement).getContext("2d") as CanvasRenderingContext2D;
const empty = document.getElementById("empty") as HTMLElement;
const message = document.getElementById("message") as HTMLElement;
const choose = document.getElementById("pick") as HTMLButtonElement;
const change = document.getElementById("change") as HTMLButtonElement;

const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true });
renderer.outputColorSpace = THREE.SRGBColorSpace;
const scene = new THREE.Scene();
const camera = new THREE.PerspectiveCamera(24, 1, 0.1, 20);
// MToon models want one key light at π; more ambient than this washes out white clothes.
const light = new THREE.DirectionalLight(0xffffff, Math.PI * 0.86);
light.position.set(0.6, 1.2, 2);
scene.add(light, new THREE.AmbientLight(0xffffff, 0.25));
// What the eyes follow: in front of the camera, moved a little by the pointer.
const gaze = new THREE.Object3D();
scene.add(gaze);

let vrm: VRM | null = null;
/** Head height, and head size measured from neck to head: the frame and the marks scale with it. */
let headY = 1.4, unit = 0.1;
/** Top of the hair, ears included. */
let topY = 1.6;
let file = "model";
let clips = false;
let cueNow: { name: string; start: number; until: number } | null = null;
let nextBlink = performance.now() + 2000;
let blinkStart = -1;
/** Vowels of the text being written, said one by one. */
const mouthQueue: string[] = [];
let vowel = "";
let vowelUntil = 0;
let pointer = { x: 0, y: 0 };

function show(content: string, error = false) {
  message.textContent = content;
  message.classList.toggle("error", error);
  empty.hidden = false;
  change.hidden = true;
}

/** Aims the camera at the head and chest; `wide` leaves room for raised hands. */
function frameModel(wide: boolean) {
  const bottom = headY - unit * (wide ? 3.7 : 4.4), top = topY + unit * 0.45;
  const middle = (top + bottom) / 2;
  camera.position.set(0, middle, (top - bottom) / 2 / Math.tan((camera.fov * Math.PI) / 360));
  camera.lookAt(0, middle, 0);
}

function resize() {
  if (clips) return;
  const width = window.innerWidth, height = Math.max(1, window.innerHeight), ratio = Math.min(window.devicePixelRatio, 2);
  renderer.setPixelRatio(ratio);
  renderer.setSize(width, height, false);
  marks.canvas.width = width * ratio;
  marks.canvas.height = height * ratio;
  camera.aspect = width / height;
  camera.updateProjectionMatrix();
}

async function load(data: ArrayBuffer) {
  message.textContent = text.loading;
  const loader = new GLTFLoader();
  loader.register((parser) => new VRMLoaderPlugin(parser));
  const gltf = await loader.parseAsync(data, "").catch(() => { throw new Error(text.unreadable); });
  const next = gltf.userData.vrm as VRM | undefined;
  if (!next) throw new Error(text.notVrm);
  VRMUtils.removeUnnecessaryVertices(gltf.scene);
  VRMUtils.combineSkeletons(gltf.scene);
  VRMUtils.rotateVRM0(next);
  next.scene.traverse((object) => { object.frustumCulled = false; });
  if (vrm) {
    scene.remove(vrm.scene);
    VRMUtils.deepDispose(vrm.scene);
  }
  vrm = next;
  scene.add(vrm.scene);
  if (vrm.lookAt) vrm.lookAt.target = gaze;
  vrm.scene.updateMatrixWorld(true);
  const at = (name: VRMHumanBoneName) => vrm?.humanoid.getNormalizedBoneNode(name)?.getWorldPosition(new THREE.Vector3());
  const head = at("head"), hips = at("hips");
  headY = (head?.y ?? 1.4) + 0.07;
  // Proportions differ (chibi heads are huge): the torso gives a size every humanoid has.
  unit = Math.max(0.05, ((head?.y ?? 1.4) - (hips?.y ?? 0.9)) * 0.21);
  // Still in its T-pose, so the highest point is the head's; a raised staff or wings do not count.
  topY = Math.max(headY + unit * 1.2, Math.min(headY + unit * 3, new THREE.Box3().setFromObject(vrm.scene).max.y));
  frameModel(false);
  empty.hidden = true;
  change.hidden = false;
}

/** Vowels of `value` without Vietnamese marks: "chào bạn" → a, a, a. */
function vowels(value: string) {
  return [...value.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase()].flatMap((c) => VOWELS[c] ? [VOWELS[c]] : []);
}

type Turn = [x: number, y: number, z: number];
type Pose = Partial<Record<VRMHumanBoneName, Turn>>;

/** Arms down from the T-pose, elbows and fingers a little bent, breathing. */
function rest(phase: number): Pose {
  const breath = Math.sin(phase * TAU);
  const pose: Pose = {
    leftUpperArm: [0, 0, -1.2 - breath * 0.012], rightUpperArm: [0, 0, 1.2 + breath * 0.012],
    leftLowerArm: [0, -0.25, 0], rightLowerArm: [0, 0.25, 0],
    chest: [breath * 0.016, 0, 0], spine: [0, 0, 0], neck: [0, 0, 0], head: [breath * 0.012, 0, 0],
    leftShoulder: [0, 0, 0], rightShoulder: [0, 0, 0],
  };
  for (const finger of ["Index", "Middle", "Ring", "Little"]) for (const joint of ["Proximal", "Intermediate"]) {
    pose[`left${finger}${joint}` as VRMHumanBoneName] = [0, 0, -0.25];
    pose[`right${finger}${joint}` as VRMHumanBoneName] = [0, 0, 0.25];
  }
  return pose;
}

function fists(): Pose {
  const pose: Pose = {};
  for (const finger of ["Index", "Middle", "Ring", "Little"]) for (const joint of ["Proximal", "Intermediate", "Distal"]) {
    pose[`left${finger}${joint}` as VRMHumanBoneName] = [0, 0, -1.4];
    pose[`right${finger}${joint}` as VRMHumanBoneName] = [0, 0, 1.4];
  }
  return pose;
}

/** Body acting per cue. Every curve starts and ends the loop at the same place. */
const ACTS: Record<string, (phase: number) => Pose> = {
  happy: (p) => {
    const bob = Math.sin(p * TAU * 2);
    return { ...fists(),
      leftUpperArm: [0, -0.5, -0.95 + bob * 0.06], rightUpperArm: [0, 0.5, 0.95 - bob * 0.06],
      leftLowerArm: [0, -2.25, 0], rightLowerArm: [0, 2.25, 0],
      leftShoulder: [0, 0, 0.1 + bob * 0.05], rightShoulder: [0, 0, -0.1 - bob * 0.05],
      head: [-0.05, 0, Math.sin(p * TAU) * 0.14], spine: [0, 0, Math.sin(p * TAU) * 0.04] };
  },
  sad: (p) => ({
    head: [0.14 + Math.sin(p * TAU) * 0.03, Math.sin(p * TAU) * 0.05, 0.08], neck: [0.05, 0, 0], chest: [0.1, 0, 0],
    leftShoulder: [0, 0.08, -0.12], rightShoulder: [0, -0.08, 0.12],
    leftUpperArm: [0, 0, -1.32], rightUpperArm: [0, 0, 1.32] }),
  angry: (p) => {
    const shiver = Math.sin(p * TAU * 6) * 0.012;
    return { ...fists(),
      head: [0.12, shiver, 0], chest: [0.06, shiver, 0], leftShoulder: [0, 0, 0.12], rightShoulder: [0, 0, -0.12],
      leftUpperArm: [0, -0.4, -1 + shiver], rightUpperArm: [0, 0.4, 1 + shiver],
      leftLowerArm: [0, -1.95, 0], rightLowerArm: [0, 1.95, 0] };
  },
  surprised: (p) => {
    // A start at the beginning of the loop, settling before its end.
    const jump = Math.exp(-p * 5) * Math.sin(Math.min(1, p * 8) * Math.PI / 2);
    return {
      head: [-0.12 - jump * 0.12, 0, 0], chest: [-0.06 - jump * 0.06, 0, 0],
      leftShoulder: [0, 0, 0.14 + jump * 0.1], rightShoulder: [0, 0, -0.14 - jump * 0.1],
      leftUpperArm: [0, -0.35, -0.85 + jump * 0.12], rightUpperArm: [0, 0.35, 0.85 - jump * 0.12],
      leftLowerArm: [0, -2.05, 0], rightLowerArm: [0, 2.05, 0] };
  },
  relaxed: (p) => ({
    head: [0.02, 0, 0.1 + Math.sin(p * TAU) * 0.08], spine: [0, 0, Math.sin(p * TAU) * 0.035], chest: [0, Math.sin(p * TAU) * 0.03, 0] }),
  wave: (p) => {
    const swing = Math.sin(p * TAU * 3) * 0.22;
    return { rightUpperArm: [0, 0.35, 1.1], rightLowerArm: [0, 0.2, -2.72 + swing], rightHand: [0, 0, swing * 0.5],
      rightIndexProximal: [0, 0, 0], rightMiddleProximal: [0, 0, 0], rightRingProximal: [0, 0, 0], rightLittleProximal: [0, 0, 0],
      head: [0, 0, 0.09 + Math.sin(p * TAU) * 0.03], spine: [0, 0, 0.03] };
  },
  nod: (p) => ({ head: [0.1 - Math.cos(p * TAU * 2) * 0.13, 0, 0], neck: [0.03 - Math.cos(p * TAU * 2) * 0.03, 0, 0] }),
  shake: (p) => ({ head: [0.04, Math.sin(p * TAU * 2) * 0.32, 0], neck: [0, Math.sin(p * TAU * 2) * 0.06, 0] }),
};
/** Faces of the gestures, which are not emotions themselves. */
const FACE_OF: Record<string, [Emotion, number]> = { wave: ["happy", 0.75], nod: ["relaxed", 0.6], shake: ["sad", 0.35] };

/** Sets the body: the resting pose with `cue`'s acting mixed in by `amount`. */
function pose(phase: number, cue: string, amount: number) {
  if (!vrm) return;
  const base = rest(phase), act = ACTS[cue]?.(phase) ?? {};
  for (const name of new Set([...Object.keys(base), ...Object.keys(act)]) as Set<VRMHumanBoneName>) {
    const node = vrm.humanoid.getNormalizedBoneNode(name);
    if (!node) continue;
    const from = base[name] ?? [0, 0, 0], to = act[name] ?? from;
    node.rotation.set(from[0] + (to[0] - from[0]) * amount, from[1] + (to[1] - from[1]) * amount, from[2] + (to[2] - from[2]) * amount);
  }
}

function faceOf(cue: string): [Emotion, number] | null {
  return (EMOTIONS as readonly string[]).includes(cue) ? [cue as Emotion, 1] : FACE_OF[cue] ?? null;
}

const point = new THREE.Vector3();
/** Where the face is on a canvas of this size. */
function face(width: number, height: number): Face {
  // The normalized bone: a file's own bones may point any way.
  const head = vrm?.humanoid.getNormalizedBoneNode("head");
  head?.updateWorldMatrix(true, false);
  point.set(0, unit * 0.62 + 0.012, unit * 0.6);
  if (head) head.localToWorld(point); else point.set(0, headY, 0);
  const distance = camera.position.distanceTo(point);
  const scale = height / (2 * distance * Math.tan((camera.fov * Math.PI) / 360));
  point.project(camera);
  return { center: { x: (point.x + 1) / 2 * width, y: (1 - point.y) / 2 * height }, width: unit * 2.3 * scale };
}

function approach(current: number, target: number, rate: number, dt: number) {
  return current + (target - current) * Math.min(1, rate * dt);
}

let last = performance.now();
let acting = 0;
let actingCue = "";
function frame() {
  if (clips) return;
  requestAnimationFrame(frame);
  const now = performance.now();
  const dt = Math.min(0.1, (now - last) / 1000);
  last = now;
  marks.clearRect(0, 0, marks.canvas.width, marks.canvas.height);
  if (vrm) {
    if (cueNow && now > cueNow.until) cueNow = null;
    // The old acting fades before a new one starts.
    acting = approach(acting, cueNow && cueNow.name === actingCue ? 1 : 0, 7, dt);
    if (cueNow && cueNow.name !== actingCue && acting < 0.05) actingCue = cueNow.name;
    const phase = ((now - (cueNow?.start ?? 0)) / 1000 / LOOP) % 1;
    pose(phase, actingCue, acting);
    const faces = vrm.expressionManager;
    if (faces) {
      const feeling = cueNow ? faceOf(cueNow.name) : null;
      for (const name of EMOTIONS) faces.setValue(name, approach(faces.getValue(name) ?? 0, feeling?.[0] === name ? feeling[1] : 0, 6, dt));
      // Blinks, not while smiling with closed eyes.
      if (blinkStart < 0 && now > nextBlink) blinkStart = now;
      let blink = 0;
      if (blinkStart >= 0) {
        const p = (now - blinkStart) / 160;
        blink = p < 1 ? Math.sin(p * Math.PI) : 0;
        if (p >= 1) { blinkStart = -1; nextBlink = now + 2500 + Math.random() * 3500; }
      }
      faces.setValue("blink", feeling?.[0] === "happy" ? 0 : blink);
      // Mouth: one vowel of the written text at a time while the model writes.
      if (now > vowelUntil) {
        vowel = mouthQueue.shift() ?? "";
        vowelUntil = now + 85;
        if (mouthQueue.length > 40) mouthQueue.splice(0, mouthQueue.length - 40);
      }
      for (const name of new Set(Object.values(VOWELS))) faces.setValue(name, approach(faces.getValue(name) ?? 0, name === vowel ? 0.75 : 0, 18, dt));
    }
    gaze.position.set(camera.position.x + pointer.x * 0.4, headY + pointer.y * 0.25, camera.position.z);
    vrm.update(dt);
    renderer.render(scene, camera);
    if (acting > 0.3) {
      marks.globalAlpha = acting;
      drawMarks(marks, actingCue, face(marks.canvas.width, marks.canvas.height), phase);
      marks.globalAlpha = 1;
    }
  } else renderer.render(scene, camera);
}

/** Draws one cue as a loop: no clock, so every machine gives the same frames. */
async function clip(request: ClipRequest) {
  const model = vrm;
  if (!model) return;
  const { cue, size } = request, step = LOOP / (request.columns * request.rows);
  renderer.setPixelRatio(1);
  // Twice the size, scaled down: smoother outlines than the multisampling alone.
  renderer.setSize(size * 2, size * 2, false);
  camera.aspect = 1;
  camera.updateProjectionMatrix();
  frameModel(true);
  gaze.position.set(0, headY, camera.position.z);
  const feeling = faceOf(cue), faces = model.expressionManager;
  function set(phase: number) {
    pose(phase, cue, 1);
    for (const name of EMOTIONS) faces?.setValue(name, feeling?.[0] === name ? feeling[1] : 0);
    for (const name of new Set(Object.values(VOWELS))) faces?.setValue(name, 0);
    // One blink per loop, unless the feeling already moves the eyes.
    const p = (phase - 0.7) / 0.1;
    faces?.setValue("blink", !feeling && p > 0 && p < 1 ? Math.sin(p * Math.PI) : 0);
  }
  set(0);
  model.update(0);
  model.springBoneManager?.reset();
  // One loop unseen, so hair and clothes already swing as they will at the end of the loop.
  for (let t = 0; t < LOOP; t += step) { set(t / LOOP); model.update(step); }
  await sendClip(request, (ctx, phase, width) => {
    set(phase);
    model.update(step);
    renderer.render(scene, camera);
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(canvas, 0, 0, width, width);
    drawMarks(ctx, cue, face(width, width), phase);
  });
}

async function open(data: ArrayBuffer | null, error?: string) {
  try {
    if (error) throw new Error(error);
    await load(data ?? await fetch("sample.vrm").then((response) => { if (!response.ok) throw new Error(text.empty); return response.arrayBuffer(); }));
    if (clips) loaded();
  } catch (problem) {
    const reason = problem instanceof Error ? problem.message : String(problem);
    if (clips) loaded(reason);
    else if (!vrm || data || error) show(reason, true);
  }
}

window.addEventListener("message", (event: MessageEvent<Message>) => {
  // Only the app that framed this panel talks to it.
  if (event.source !== window.parent) return;
  const data = event.data;
  if (!data || typeof data.type !== "string") return;
  if (data.type === "harness:hello" || data.type === "harness:theme") {
    document.body.classList.toggle("dark", data.theme === "dark");
    if (data.type === "harness:theme") return;
    text = data.language === "en" ? TEXT.en : TEXT.vi;
    document.documentElement.lang = data.language === "en" ? "en" : "vi";
    choose.textContent = text.pick;
    change.textContent = text.change;
    message.textContent = text.loading;
    choose.hidden = false;
    file = data.file ?? "model";
    clips = data.clips === true;
    post({ type: "harness:loadFile", key: file });
  } else if (data.type === "harness:file" && data.key === file) {
    // Nothing picked yet: the sample. A cancelled dialog changes nothing.
    if (data.data || data.error || !vrm) void open(data.data, data.error);
  } else if (data.type === "harness:clip") {
    void clip(data);
  } else if (data.type === "harness:cue") {
    const now = performance.now();
    cueNow = data.cue === "neutral" ? null : { name: data.cue, start: now, until: now + ((GESTURES as readonly string[]).includes(data.cue) ? LOOP : LOOP * 2) * 1000 };
  } else if (data.type === "harness:turn") {
    if (data.phase === "delta" && data.text) mouthQueue.push(...vowels(data.text));
    if (data.phase === "end") mouthQueue.length = 0;
  }
});

function pick() {
  post({ type: "harness:pickFile", key: file, extensions: ["vrm"] });
}
choose.addEventListener("click", pick);
change.addEventListener("click", pick);
window.addEventListener("pointermove", (event) => {
  pointer = { x: (event.clientX / window.innerWidth) * 2 - 1, y: 1 - (event.clientY / window.innerHeight) * 2 };
});
window.addEventListener("resize", resize);
resize();
frame();
post({ type: "harness:ready" });
