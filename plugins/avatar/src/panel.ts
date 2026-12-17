// Avatar panel: a VRM model that follows the chat. Built to ../panel.js (npm run build:avatar).
//
// It runs in the app's plugin panel sandbox (src-tauri/src/panels.rs): no network, no Tauri.
// The app sends what the model writes ("harness:turn") and the cues it wrote ("harness:cue",
// e.g. happy, wave); the model file comes from the person's own pick ("harness:file").
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { VRMLoaderPlugin, VRMUtils } from "@pixiv/three-vrm";
import type { VRM, VRMHumanBoneName } from "@pixiv/three-vrm";

type Message =
  | { type: "harness:hello"; theme: string }
  | { type: "harness:theme"; theme: string }
  | { type: "harness:turn"; phase: "start" | "delta" | "end"; text?: string }
  | { type: "harness:cue"; cue: string }
  | { type: "harness:file"; key: string; data: ArrayBuffer | null; error?: string };

const EMOTIONS = ["happy", "sad", "angry", "surprised", "relaxed"] as const;
type Emotion = (typeof EMOTIONS)[number];
type Gesture = "wave" | "nod" | "shake";
const VOWELS: Record<string, string> = { a: "aa", e: "ee", i: "ih", y: "ih", o: "oh", u: "ou" };

const canvas = document.querySelector("canvas") as HTMLCanvasElement;
const empty = document.getElementById("empty") as HTMLElement;
const message = document.getElementById("message") as HTMLElement;
const change = document.getElementById("change") as HTMLButtonElement;

const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
renderer.outputColorSpace = THREE.SRGBColorSpace;
const scene = new THREE.Scene();
const camera = new THREE.PerspectiveCamera(28, 1, 0.1, 20);
camera.position.set(0, 1.35, 1.7);
const light = new THREE.DirectionalLight(0xffffff, Math.PI);
light.position.set(1, 1.5, 2);
scene.add(light, new THREE.AmbientLight(0xffffff, 0.8));
// What the eyes follow: in front of the camera, moved a little by the pointer.
const gaze = new THREE.Object3D();
scene.add(gaze);

let vrm: VRM | null = null;
let emotion: { name: Emotion; until: number } | null = null;
let gesture: { name: Gesture; start: number; length: number } | null = null;
let nextBlink = performance.now() + 2000;
let blinkStart = -1;
/** Vowels of the text being written, said one by one. */
const mouthQueue: string[] = [];
let vowel = "";
let vowelUntil = 0;
let pointer = { x: 0, y: 0 };

function post(data: Record<string, unknown>) {
  window.parent.postMessage(data, "*");
}

function show(text: string, error = false) {
  message.textContent = text;
  message.classList.toggle("error", error);
  empty.hidden = false;
  change.hidden = true;
}

function resize() {
  const width = window.innerWidth, height = Math.max(1, window.innerHeight);
  renderer.setSize(width, height, false);
  camera.aspect = width / height;
  camera.updateProjectionMatrix();
}

async function load(data: ArrayBuffer) {
  message.textContent = "Đang nạp mô hình…";
  const loader = new GLTFLoader();
  loader.register((parser) => new VRMLoaderPlugin(parser));
  const gltf = await loader.parseAsync(data, "").catch(() => {
    throw new Error("Không đọc được tệp này: cần một mô hình VRM (.vrm).");
  });
  const next = gltf.userData.vrm as VRM | undefined;
  if (!next) throw new Error("Tệp này không phải mô hình VRM.");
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
  // Frame head and shoulders.
  const head = vrm.humanoid.getNormalizedBoneNode("head");
  const y = head ? head.getWorldPosition(new THREE.Vector3()).y : 1.4;
  camera.position.set(0, y - 0.05, 1.5);
  camera.lookAt(0, y - 0.12, 0);
  empty.hidden = true;
  change.hidden = false;
}

function bone(name: VRMHumanBoneName) {
  return vrm?.humanoid.getNormalizedBoneNode(name) ?? null;
}

/** Vowels of `text` without Vietnamese marks: "chào bạn" → a, a, a. */
function vowels(text: string) {
  return [...text.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase()].flatMap((c) => VOWELS[c] ? [VOWELS[c]] : []);
}

function cue(name: string) {
  const now = performance.now();
  if (name === "neutral") emotion = null;
  else if ((EMOTIONS as readonly string[]).includes(name)) emotion = { name: name as Emotion, until: now + 4000 };
  else if (name === "wave" || name === "nod" || name === "shake") gesture = { name, start: now, length: name === "wave" ? 2200 : 1100 };
}

function approach(current: number, target: number, rate: number, dt: number) {
  return current + (target - current) * Math.min(1, rate * dt);
}

let last = performance.now();
function frame() {
  requestAnimationFrame(frame);
  const now = performance.now();
  const dt = Math.min(0.1, (now - last) / 1000);
  last = now;
  const t = now / 1000;
  if (vrm) {
    const faces = vrm.expressionManager;
    if (faces) {
      // Emotions fade in and out.
      if (emotion && now > emotion.until) emotion = null;
      for (const name of EMOTIONS) faces.setValue(name, approach(faces.getValue(name) ?? 0, emotion?.name === name ? 1 : 0, 6, dt));
      // Blinks, not while smiling with closed eyes.
      if (blinkStart < 0 && now > nextBlink) blinkStart = now;
      let blink = 0;
      if (blinkStart >= 0) {
        const p = (now - blinkStart) / 160;
        blink = p < 1 ? Math.sin(p * Math.PI) : 0;
        if (p >= 1) { blinkStart = -1; nextBlink = now + 2500 + Math.random() * 3500; }
      }
      faces.setValue("blink", emotion?.name === "happy" ? 0 : blink);
      // Mouth: one vowel of the written text at a time while the model writes.
      if (now > vowelUntil) {
        vowel = mouthQueue.shift() ?? "";
        vowelUntil = now + 85;
        if (mouthQueue.length > 40) mouthQueue.splice(0, mouthQueue.length - 40);
      }
      for (const name of Object.values(VOWELS)) faces.setValue(name, approach(faces.getValue(name) ?? 0, name === vowel ? 0.75 : 0, 18, dt));
    }
    // Arms down from the T-pose, breathing, and a gesture on top.
    const left = bone("leftUpperArm"), right = bone("rightUpperArm"), rightLower = bone("rightLowerArm");
    const head = bone("head"), chest = bone("chest") ?? bone("spine");
    if (left) left.rotation.z = -1.15;
    if (right) right.rotation.z = 1.15;
    if (rightLower) rightLower.rotation.z = 0;
    if (chest) chest.rotation.x = Math.sin(t * 1.6) * 0.015;
    if (head) { head.rotation.x = Math.sin(t * 0.7) * 0.02; head.rotation.y = 0; }
    if (gesture) {
      const p = (now - gesture.start) / gesture.length;
      if (p >= 1) gesture = null;
      else {
        const ease = Math.sin(Math.min(1, p * 4) * Math.PI / 2) * Math.sin(Math.min(1, (1 - p) * 4) * Math.PI / 2);
        if (gesture.name === "wave" && right && rightLower) {
          right.rotation.z = 1.15 - ease * 2.4;
          rightLower.rotation.z = -ease * (0.5 + Math.sin(t * 12) * 0.35);
        } else if (gesture.name === "nod" && head) {
          head.rotation.x = Math.sin(p * Math.PI * 4) * 0.22 * ease;
        } else if (gesture.name === "shake" && head) {
          head.rotation.y = Math.sin(p * Math.PI * 4) * 0.3 * ease;
        }
      }
    }
    gaze.position.set(camera.position.x + pointer.x * 0.4, camera.position.y + pointer.y * 0.25, camera.position.z);
    vrm.update(dt);
  }
  renderer.render(scene, camera);
}

window.addEventListener("message", (event: MessageEvent<Message>) => {
  // Only the app that framed this panel talks to it.
  if (event.source !== window.parent) return;
  const data = event.data;
  if (!data || typeof data.type !== "string") return;
  if (data.type === "harness:hello" || data.type === "harness:theme") {
    document.body.classList.toggle("dark", data.theme === "dark");
    if (data.type === "harness:hello") post({ type: "harness:loadFile", key: "model" });
  } else if (data.type === "harness:file" && data.key === "model") {
    if (data.error) show(data.error, true);
    else if (data.data) load(data.data).catch((error: unknown) => show(error instanceof Error ? error.message : String(error), true));
    else if (!vrm) show("Chọn một mô hình VRM (.vrm) trên máy, ví dụ nhân vật tạo bằng VRoid Studio. Tệp chỉ được đọc trên máy này.");
  } else if (data.type === "harness:cue") {
    cue(data.cue);
  } else if (data.type === "harness:turn") {
    if (data.phase === "delta" && data.text) mouthQueue.push(...vowels(data.text));
    if (data.phase === "end") mouthQueue.length = 0;
  }
});

function pick() {
  post({ type: "harness:pickFile", key: "model", extensions: ["vrm"] });
}
(document.getElementById("pick") as HTMLButtonElement).addEventListener("click", pick);
change.addEventListener("click", pick);
window.addEventListener("pointermove", (event) => {
  pointer = { x: (event.clientX / window.innerWidth) * 2 - 1, y: 1 - (event.clientY / window.innerHeight) * 2 };
});
window.addEventListener("resize", resize);
resize();
frame();
post({ type: "harness:ready" });
