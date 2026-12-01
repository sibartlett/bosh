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
  | "queue"
  | "skipIntro"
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
const letters = new Set([
  "k",
  "K",
  "j",
  "J",
  "l",
  "L",
  "f",
  "F",
  "m",
  "M",
  "c",
  "C",
  "n",
  "N",
  "q",
  "Q",
  "s",
  "S",
  "<",
  ">",
  "?",
]);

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
    case "q":
    case "Q":
      return "queue";
    case "s":
    case "S":
      return "skipIntro";
    case "?":
      return "help";
  }
  if (/^[0-9]$/.test(key)) return { jump: Number(key) };
  return null;
}

/**
 * The keys, as `?` lists them: the keys, the word between them, what they
 * do (`player:help.does`). A key named in words is `player:help.keys`'s.
 */
export const KEYS: [string[], "or" | "and" | "to" | null, KeyDoes][] = [
  [["space", "K"], "or", "playPause"],
  [["J", "L"], "and", "back10"],
  [["left", "right"], "and", "back5"],
  [["up", "down"], "and", "volume"],
  [["pageUp", "pageDown"], "and", "minute"],
  [["F"], null, "fullScreen"],
  [["M"], null, "mute"],
  [["C"], null, "subtitles"],
  [["N"], null, "next"],
  [["shift", "N"], null, "previous"],
  [["Q"], null, "queue"],
  [["S"], null, "skipIntro"],
  [["<", ">"], "and", "speed"],
  [["0", "9"], "to", "jump"],
  [["?"], null, "help"],
  [["esc"], null, "close"],
];

export type KeyDoes =
  | "playPause"
  | "back10"
  | "back5"
  | "volume"
  | "minute"
  | "fullScreen"
  | "mute"
  | "subtitles"
  | "next"
  | "previous"
  | "queue"
  | "skipIntro"
  | "speed"
  | "jump"
  | "help"
  | "close";
