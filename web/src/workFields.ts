// The fields of Edit details in words (specs/web.md, DESIGN.md#saving-in-a-dialog):
// what each is called, and its value as its control shows and gives it.
import { i18n, locale, t } from "./i18n";

/** A provider's name as people know it: "TMDB". */
export function providerName(provider?: string | null): string {
  if (!provider) return t("work:providers.unknown");
  const key = `work:providers.${provider}`;
  return i18n.exists(key)
    ? t(key as `work:providers.${"tmdb" | "imdb" | "tvdb"}`)
    : provider.toLocaleUpperCase(locale());
}

/** A field's name: "Sort title", a show's date "First aired"; one the client doesn't know, as the server names it. */
export function fieldLabel(field: string, kind: string): string {
  if (field === "date" && kind === "show") return t("shows:side.firstAired");
  const key = `work:fields.${field}`;
  return i18n.exists(key)
    ? t(
        key as `work:fields.${"title" | "sort_title" | "original_title" | "date" | "content_rating" | "genres" | "tagline" | "summary"}`,
      )
    : field;
}

/** A field's name within a sentence: "genres", a show's date "first air date". */
export function fieldSaid(field: string, kind: string): string {
  if (field === "date" && kind === "show") return t("work:edit.firstAirDate");
  return fieldLabel(field, kind).toLocaleLowerCase(locale());
}

/** A field's value as its control shows it: genres joined by commas, which `valueOf` splits on, in every language. */
export function valueText(value: unknown): string {
  if (Array.isArray(value)) return value.map(String).join(", ");
  return value == null ? "" : String(value);
}

/** What a control's text sets the field to: genres a list, nothing as null. */
export function valueOf(field: string, text: string): string[] | string | null {
  if (field === "genres") {
    return text
      .split(",")
      .map((genre) => genre.trim())
      .filter(Boolean);
  }
  return text.trim() === "" ? null : text.trim();
}

/** Where a value or a picture came from, in words. */
export function sourceName(source: string, provider?: string | null): string {
  if (source === "provider") return providerName(provider);
  const key = `work:sources.${source}`;
  return i18n.exists(key) ? t(key as `work:sources.${"local" | "embedded" | "generated" | "owner"}`) : source;
}
