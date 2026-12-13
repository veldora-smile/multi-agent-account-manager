import { english } from "./locales/en";
import { indonesian } from "./locales/id";

export type AppLanguage = "en" | "id";

const LANGUAGE_STORAGE_KEY = "maam_language";
const LANGUAGE_MIGRATION_KEY = "maam_language_migrated_v1";

// Per-language translation maps. Stack v0.5.60: the Chinese UI option
// was removed (the user cannot read it); only English/Indonesian remain.
const translations: Readonly<
  Record<AppLanguage, Readonly<Record<string, string>>>
> = {
  en: english,
  id: indonesian,
};

function detectFreshLanguage(): AppLanguage {
  try {
    const nav = (navigator.language || "").toLowerCase();
    if (nav.startsWith("id")) return "id";
  } catch {
    // ignore — fall through to English
  }
  return "en";
}

function loadLanguage(): AppLanguage {
  try {
    const saved = localStorage.getItem(LANGUAGE_STORAGE_KEY);
    if (saved && saved.startsWith("zh")) {
      // Stack v0.5.60: Chinese option removed — a stored zh value
      // falls back to English (and is overwritten so it stays gone).
      localStorage.setItem(LANGUAGE_STORAGE_KEY, "en");
      localStorage.setItem(LANGUAGE_MIGRATION_KEY, "1");
      return "en";
    }
    if (saved === "en" || saved === "id") return saved;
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
