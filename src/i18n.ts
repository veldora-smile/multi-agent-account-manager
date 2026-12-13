import { english } from "./locales/en";
import { indonesian } from "./locales/id";
import { chinese } from "./locales/zh";

export type AppLanguage = "en" | "id" | "zh";

const LANGUAGE_STORAGE_KEY = "maam_language";

// Per-language translation maps. Stack v0.5.63: Chinese restored for
// international users (explicit request); EN/ID never show Chinese.
const translations: Readonly<
  Record<AppLanguage, Readonly<Record<string, string>>>
> = {
  en: english,
  id: indonesian,
  zh: chinese,
};

function detectFreshLanguage(): AppLanguage {
  try {
    const nav = (navigator.language || "").toLowerCase();
    if (nav.startsWith("id")) return "id";
    if (nav.startsWith("zh")) return "zh";
  } catch {
    // ignore — fall through to English
  }
  return "en";
}

function loadLanguage(): AppLanguage {
  try {
    const saved = localStorage.getItem(LANGUAGE_STORAGE_KEY);
    if (saved === "en" || saved === "id" || saved === "zh") return saved;
    if (saved && saved.startsWith("zh")) return "zh";
  } catch {
  }
  return detectFreshLanguage();
}

let language = loadLanguage();
document.documentElement.lang = language;

export function getLanguage(): AppLanguage {
  return language;
}

export function setLanguage(next: AppLanguage): void {
  language = next;
  document.documentElement.lang = next;
  try {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, next);
  } catch {
  }
}

export function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

type MessageValue = string | number | boolean | null | undefined;

function interpolate(message: string, values: MessageValue[]): string {
  if (values.length === 0) return message;
  return message.replace(/\{(\d+)\}/g, (placeholder, index) =>
    Number(index) < values.length ? String(values[Number(index)]) : placeholder
  );
}

function lookup(source: string): string {
  const map = translations[language];
  if (map && Object.hasOwn(map, source)) return map[source];
  // Indonesian falls back to English for any key missing from id.ts.
  if (language !== "en") {
    const enMap: Readonly<Record<string, string>> = english;
    if (Object.hasOwn(enMap, source)) return enMap[source];
  }
  return source;
}

export function t(source: string, ...values: MessageValue[]): string {
  return interpolate(lookup(source), values);
}

export function tHtml(source: string, ...values: MessageValue[]): string {
  return interpolate(escapeHtml(lookup(source)), values);
}
