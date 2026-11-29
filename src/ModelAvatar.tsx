import { Cpu } from "lucide-react";

const brandIcons: ReadonlyArray<readonly [RegExp, string]> = [
  [/^(?:gpt|chatgpt|openai|o[134])(?:$|[.\d_-])/, "openai"],
  [/^deepseek(?:$|[.\d_-])/, "deepseek-color"],
  [/^(?:qwen|qwq|qvq)(?:$|[.\d_-])/, "qwen-color"],
  [/^gemma(?:$|[.\d_-])/, "gemma-color"],
  [/^gemini(?:$|[.\d_-])/, "gemini-color"],
  [/^(?:llama|meta-llama|codellama)(?:$|[.\d_-])/, "meta-color"],
  [/^(?:mistral|minis?tral|mixtral|magistral|codestral|devstral|pixtral)(?:$|[.\d_-])/, "mistral-color"],
  [/^claude(?:$|[.\d_-])/, "anthropic"],
  [/^phi(?:$|[.\d_-])/, "microsoft-color"],
  [/^(?:nemotron|nvidia)(?:$|[.\d_-])/, "nvidia-color"],
  [/^granite(?:$|[.\d_-])/, "ibm"],
  [/^(?:kimi|moonshot)(?:$|[.\d_-])/, "moonshot"],
];

export function modelBrandIcon(model: string) {
  const name = model.trim().toLowerCase().split(":")[0].split("/").at(-1) ?? "";
  return brandIcons.find(([pattern]) => pattern.test(name))?.[1];
}

/** The adjacent model name identifies the logo for assistive technology. */
export function ModelAvatar({ model, size = 16 }: { model: string; size?: number }) {
  const icon = modelBrandIcon(model);
  if (!icon) return <Cpu className="model-avatar" size={size} aria-hidden="true" />;
  return <img className={`model-avatar${icon === "openai" || icon === "anthropic" || icon === "ibm" || icon === "moonshot" ? " mono" : ""}`} src={`/model-icons/${icon}.svg`} width={size} height={size} alt="" draggable={false} />;
}
