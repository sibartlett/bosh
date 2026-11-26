// The player's keys (DESIGN.md#focus-and-keyboard), listed with `?`: what a
// key press asks for, given where focus is. Escape is the player's own, as
// it closes what's open first.

export type Command =
  | "toggle"
  | "back10"
  | "forward10"
  | "back5"
  | "forward5"
  | "louder"
  | "quieter"
  | "fullScreen"
  | "mute"
  | "subtitles"
  | "next"
  | "previous"
  | "slower"
  | "faster"
  | "help"
  | { jump: number };

/** Where focus is when a key is pressed. */
export interface Focus {
  /** A field: a radio, a range, a text box. */
  inField: boolean;
  /** A button or a link, which Space and Enter press. */
  onButton: boolean;
  /** A panel is open, whose radios Up and Down move through. */
  inPanel: boolean;
}

/** Keys a field keeps for itself, unless they're the player's letters. */
const letters = new Set(["k", "K", "j", "J", "l", "L", "f", "F", "m", "M", "c", "C", "n", "N", "<", ">", "?"]);

/** What `key` asks of the player; null for a key it leaves alone. */
export function commandFor(key: string, focus: Focus): Command | null {
  if (focus.inField && !letters.has(key)) return null;
  switch (key) {
    case " ":
      return focus.onButton ? null : "toggle";
    case "k":
    case "K":
      return "toggle";
    case "j":
    case "J":
      return "back10";
    case "l":
    case "L":
      return "forward10";
    case "ArrowLeft":
      return "back5";
    case "ArrowRight":
      return "forward5";
    case "ArrowUp":
      return focus.inPanel ? null : "louder";
    case "ArrowDown":
      return focus.inPanel ? null : "quieter";
    case "f":
    case "F":
      return "fullScreen";
    case "m":
    case "M":
      return "mute";
    case "c":
    case "C":
      return "subtitles";
    case "n":
      return "next";
    case "N":
      return "previous";
    case "<":
      return "slower";
    case ">":
      return "faster";
    case "?":
      return "help";
  }
  if (/^[0-9]$/.test(key)) return { jump: Number(key) };
  return null;
}

/** The keys, as `?` lists them: the keys, the word between them, what they do. */
export const KEYS: [string[], "or" | "and" | "to" | null, string][] = [
  [["Space", "K"], "or", "Play or pause"],
  [["J", "L"], "and", "Back or forward 10 seconds"],
  [["Left", "Right"], "and", "Back or forward 5 seconds"],
  [["Up", "Down"], "and", "Volume up or down"],
  [["Page Up", "Page Down"], "and", "Forward or back a minute, on the seek bar"],
  [["F"], null, "Full screen"],
  [["M"], null, "Mute"],
  [["C"], null, "Subtitles on or off"],
  [["N"], null, "Next"],
  [["Shift", "N"], null, "Previous"],
  [["<", ">"], "and", "Slower or faster"],
  [["0", "9"], "to", "Jump to a tenth of the way: 3 is 30%"],
  [["?"], null, "These shortcuts"],
  [["Esc"], null, "Close a menu, or leave the player"],
];
