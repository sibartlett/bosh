/** Labels a list holds, at most. */
export const LABELS_AT_MOST = 50;

/** Characters a label holds, at most, as the server counts them. */
export const LABEL_AT_MOST = 255;

/** Labels equal without regard to ASCII case, as the server matches them. */
export function sameLabel(a: string, b: string): boolean {
  const fold = (text: string) => text.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  return fold(a) === fold(b);
}

export function hasLabel(list: readonly string[], label: string): boolean {
  return list.some((x) => sameLabel(x, label));
}
