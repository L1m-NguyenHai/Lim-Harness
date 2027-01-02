// Manga marks drawn over a character: blush, hearts, sweat, an anger mark… Every character
// panel uses them, so a VRM and a Live2D character show the same feeling the same way.

export type Point = { x: number; y: number };
/** Where the face is on the canvas, in pixels. */
export type Face = { center: Point; width: number };
type Ctx = CanvasRenderingContext2D;

const TAU = Math.PI * 2;
const wave = (phase: number, turns = 1) => Math.sin(phase * TAU * turns);
const spot = (face: Face, x: number, y: number): Point => ({ x: face.center.x + x * face.width, y: face.center.y + y * face.width });

/** Draws `path` at a point, scaled to the face, with a white rim so it reads on any background. */
function mark(ctx: Ctx, at: Point, size: number, turn: number, alpha: number, fill: string, path: (ctx: Ctx) => void) {
  ctx.save();
  ctx.translate(at.x, at.y);
  ctx.rotate(turn);
  ctx.scale(size, size);
  ctx.globalAlpha *= Math.max(0, Math.min(1, alpha));
  ctx.beginPath();
  path(ctx);
  ctx.lineJoin = "round";
  ctx.lineWidth = 0.22;
  ctx.strokeStyle = "#ffffff";
  ctx.stroke();
  ctx.fillStyle = fill;
  ctx.fill();
  ctx.restore();
}

function heart(ctx: Ctx) {
  ctx.moveTo(0, 0.5);
  ctx.bezierCurveTo(-0.9, -0.1, -0.5, -0.75, 0, -0.3);
  ctx.bezierCurveTo(0.5, -0.75, 0.9, -0.1, 0, 0.5);
}

function drop(ctx: Ctx) {
  ctx.moveTo(0, -0.6);
  ctx.bezierCurveTo(0.12, -0.2, 0.36, 0, 0.36, 0.25);
  ctx.arc(0, 0.25, 0.36, 0, Math.PI);
  ctx.bezierCurveTo(-0.36, 0, -0.12, -0.2, 0, -0.6);
}

function note(ctx: Ctx) {
  ctx.ellipse(-0.18, 0.4, 0.26, 0.19, -0.35, 0, TAU);
  ctx.moveTo(-0.02, 0.36);
  ctx.lineTo(-0.02, -0.6);
  ctx.quadraticCurveTo(0.12, -0.3, 0.42, -0.24);
  ctx.quadraticCurveTo(0.2, -0.12, 0.08, -0.2);
  ctx.lineTo(0.08, 0.36);
  ctx.closePath();
}

function exclamation(ctx: Ctx) {
  ctx.moveTo(-0.15, -0.62);
  ctx.lineTo(0.15, -0.62);
  ctx.lineTo(0.07, 0.16);
  ctx.lineTo(-0.07, 0.16);
  ctx.closePath();
  ctx.moveTo(0.13, 0.42);
  ctx.arc(0, 0.42, 0.13, 0, TAU);
}

/** A soft pink glow on each cheek with the usual slanted lines. */
function blush(ctx: Ctx, face: Face, strength: number) {
  for (const side of [-1, 1]) {
    const at = spot(face, side * 0.27, 0.2);
    ctx.save();
    ctx.translate(at.x, at.y);
    ctx.save();
    ctx.scale(face.width * 0.12, face.width * 0.065);
    const glow = ctx.createRadialGradient(0, 0, 0, 0, 0, 1);
    glow.addColorStop(0, `rgba(255, 90, 110, ${0.6 * strength})`);
    glow.addColorStop(1, "rgba(255, 90, 110, 0)");
    ctx.fillStyle = glow;
    ctx.fillRect(-1, -1, 2, 2);
    ctx.restore();
    ctx.strokeStyle = `rgba(214, 60, 84, ${0.55 * strength})`;
    ctx.lineWidth = Math.max(1, face.width * 0.012);
    ctx.lineCap = "round";
    ctx.beginPath();
    for (const step of [-1, 0, 1]) {
      ctx.moveTo((step * 0.05 + 0.014) * face.width, -0.028 * face.width);
      ctx.lineTo((step * 0.05 - 0.014) * face.width, 0.028 * face.width);
    }
    ctx.stroke();
    ctx.restore();
  }
}

/** Marks that rise and fade on both sides, half a loop apart, so the loop has no seam. */
function rising(ctx: Ctx, face: Face, phase: number, color: string, path: (ctx: Ctx) => void) {
  for (const [side, delay] of [[1, 0], [-1, 0.5]]) {
    const p = (phase + delay) % 1;
    const at = spot(face, side * (0.68 + 0.05 * wave(p)), -0.05 - p * 0.45);
    mark(ctx, at, face.width * 0.25 * (0.75 + 0.25 * p), side * 0.2 + 0.12 * wave(p), Math.sin(p * Math.PI) * 1.6, color, path);
  }
}

/** Lines hanging from the forehead, and a tear. */
function gloom(ctx: Ctx, face: Face, phase: number) {
  ctx.save();
  ctx.strokeStyle = "rgba(74, 98, 160, 0.55)";
  ctx.lineWidth = Math.max(1, face.width * 0.014);
  ctx.lineCap = "round";
  ctx.beginPath();
  for (let i = 0; i < 5; i++) {
    const top = spot(face, 0.02 + i * 0.07, -0.3);
    ctx.moveTo(top.x, top.y);
    ctx.lineTo(top.x, top.y + face.width * (0.2 + 0.03 * wave(phase) - i * 0.015));
  }
  ctx.stroke();
  ctx.restore();
  mark(ctx, spot(face, -0.24, 0.16 + phase * 0.24), face.width * 0.12, 0, Math.sin(phase * Math.PI) * 1.8, "#6db8ff", drop);
}

/** The four-corner vein, throbbing. */
function vein(ctx: Ctx, face: Face, phase: number) {
  const at = spot(face, 0.5, -0.42), size = face.width * (0.2 + 0.03 * wave(phase, 3));
  for (const [color, width] of [["#ffffff", 0.34], ["#e5383b", 0.18]] as const) {
    ctx.save();
    ctx.translate(at.x, at.y);
    ctx.rotate(0.2);
    ctx.scale(size, size);
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = "round";
    for (let i = 0; i < 4; i++) {
      ctx.rotate(Math.PI / 2);
      ctx.beginPath();
      ctx.moveTo(0.16, 0.62);
      ctx.quadraticCurveTo(0.2, 0.2, 0.62, 0.16);
      ctx.stroke();
    }
    ctx.restore();
  }
}

/** Marks per cue; `phase` runs 0 → 1 over one loop. A cue without an entry has none. */
const MARKS: Record<string, (ctx: Ctx, face: Face, phase: number) => void> = {
  happy: (ctx, face, phase) => { blush(ctx, face, 0.9); rising(ctx, face, phase, "#ff5c7a", heart); },
  sad: gloom,
  angry: vein,
  surprised: (ctx, face, phase) => mark(ctx, spot(face, 0.66, -0.42), face.width * 0.36 * (1 + 0.12 * Math.abs(wave(phase, 2))), 0.2, 1, "#ffb020", exclamation),
  relaxed: (ctx, face, phase) => { blush(ctx, face, 0.5); rising(ctx, face, phase, "#5b8def", note); },
  shake: (ctx, face, phase) => mark(ctx, spot(face, 0.55, -0.3 + 0.05 * wave(phase)), face.width * 0.22, -0.25, 1, "#6db8ff", drop),
};

/** Draws the marks of `cue` over the character. */
export function drawMarks(ctx: Ctx, cue: string, face: Face, phase: number) {
  MARKS[cue]?.(ctx, face, phase);
}
