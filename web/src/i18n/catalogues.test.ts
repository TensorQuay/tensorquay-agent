import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { LANGUAGES } from "./generated/languages";
import { argumentNames, formatMessage } from "./message";
import { catalogue } from "./translate";

const LOCALES = join("src", "i18n", "locales");
const english = catalogue(
  JSON.parse(readFileSync(join(LOCALES, "en.json"), "utf8")),
);
const argumentsOf = argumentNames;
const sample = (pattern: string) =>
  Object.fromEntries(
    Array.from(argumentsOf(pattern), (name) => [
      name,
      name === "count" ? 2 : "x",
    ]),
  );

// WEB-U-019: every shipped catalogue is valid ICU and uses the same arguments as English.
describe("WEB-U-019 catalogues", () => {
  const files = readdirSync(LOCALES).filter((name) => name.endsWith(".json"));

  // A language is complete exactly when it translates every reference message, as `pnpm i18n:report` counts; the menu
  // marks the others partial (WEB-U-032).
  it("WEB-U-032 marks a language complete only when it has every reference message", () => {
    const reference = Object.keys(english.messages);
    for (const entry of LANGUAGES) {
      const messages = (
        JSON.parse(
          readFileSync(join(LOCALES, `${entry.code}.json`), "utf8"),
        ) as { messages: Record<string, unknown> }
      ).messages;
      const complete = reference.every(
        (key) => typeof messages[key] === "string",
      );
      expect({ code: entry.code, complete: entry.complete }).toEqual({
        code: entry.code,
        complete,
      });
    }
  });

  it("lists every catalogue file as a shipped language", () => {
    expect(LANGUAGES.map((entry) => `${entry.code}.json`).sort()).toEqual(
      [...files].sort(),
    );
  });

  // Landmarks that can share a page need distinct names in every language (axe landmark-unique).
  const LANDMARKS = [
    "shell.sidebar",
    "shell.navigation",
    "list.tasks",
    "live.region",
    "start.region",
    "bar.region",
    "live.transcript",
    "composer.region",
    "toast.region",
  ] as const;
  it.each(files)("%s names each landmark distinctly", (file) => {
    const source = catalogue(
      JSON.parse(readFileSync(join(LOCALES, file), "utf8")),
    );
    const names = LANDMARKS.map(
      (key) => source.messages[key] ?? english.messages[key],
    );
    expect(new Set(names).size).toBe(names.length);
  });

  // A catalogue no native speaker has reviewed says so, in one agreed wording the report and reviewers can find.
  it.each(files)("%s marks a draft only with the agreed wording", (file) => {
    const { status } = JSON.parse(
      readFileSync(join(LOCALES, file), "utf8"),
    ) as { status?: unknown };
    expect([undefined, "draft - native review welcome"]).toContain(status);
  });

  it.each(files)(
    "%s formats every message with English's arguments",
    (file) => {
      const source = catalogue(
        JSON.parse(readFileSync(join(LOCALES, file), "utf8")),
      );
      const code = file.replace(/\.json$/, "");
      for (const [key, pattern] of Object.entries(source.messages)) {
        const reference = english.messages[key];
        expect(reference, `${code}: unknown key ${key}`).toBeDefined();
        expect(argumentsOf(pattern), `${code}: ${key}`).toEqual(
          argumentsOf(reference ?? ""),
        );
        expect(() =>
          formatMessage(pattern, sample(pattern), code),
        ).not.toThrow();
      }
    },
  );
});

// WEB-U-215 (PRD §12 item 22, FR-19): nothing in the app is specific to git. A git host is an outside service with a key,
// like any other; the agent uses git inside its sandbox like curl or pip. No message names git, a repository, a project
// or a project link, in English or in the other catalogues, except where the page must still read what was stored:
const ALLOWED: Readonly<Record<string, string>> = {
  // The transcript still shows past git_push calls and their outcomes (ADR-0037 §7: git_push is retired from the
  // catalogue, but old tasks keep their history).
  "tool.pushing": "a past git_push call",
  "tool.pushed": "a past git_push call",
  "tool.push": "a past git_push call",
  "tool.fallbackProject": "a past git_push call",
  "summary.savedProjects": "a past git_push call",
  "activity.pushRejected": "a past git_push call",
  "activity.pushOutcomeUnknown": "a past git_push call",
  "activity.pushDenied": "a past git_push call",
  "activity.pushEgress": "a past git_push call",
  "activity.pushTooLarge": "a past git_push call",
  "activity.pushTimeout": "a past git_push call",
  // A real rule until the second release: the gateway still keeps people's stored Git credentials from shared routes
  // and connectors by this prefix (ADR-0037, "Two releases"); the message goes with the prefix.
  "secrets.reservedPrefix": "the git- prefix, retired in the second release",
  // Status counts the stored Git credentials that couldn't become keys, kept for this release (ADR-0037 Amendment 4).
  "health.gitKeptTitle": "stored Git credentials kept for one release",
  "health.gitKeptAddress": "stored Git credentials kept for one release",
  "health.gitKeptWaiting": "stored Git credentials kept for one release",
};
// 仓库 isn't among them: Chinese uses it for package and image registries too, which are no git feature.
const GIT_WORDS = [/\bgit\b/i, /repositor/i, /\bprojects?\b/i, /项目/];

describe("WEB-U-215 nothing in the app is specific to git", () => {
  it("names no git, repository, project or project link in any catalogue, outside the allowed stored history", () => {
    const named = readdirSync(LOCALES)
      .filter((name) => name.endsWith(".json"))
      .flatMap((file) => {
        const { messages } = JSON.parse(
          readFileSync(join(LOCALES, file), "utf8"),
        ) as { messages: Record<string, string> };
        return Object.entries(messages)
          .filter(
            ([key, text]) =>
              !(key in ALLOWED) && GIT_WORDS.some((word) => word.test(text)),
          )
          .map(([key]) => `${file} ${key}`);
      });
    expect(named).toEqual([]);
  });

  it("allows only messages the app still uses", () => {
    for (const key of Object.keys(ALLOWED))
      expect(english.messages).toHaveProperty([key]);
  });
});

// WEB-U-201 (a UI review before 17.0): a size reads the same everywhere. The app writes sizes as `formatSize` does, in
// binary steps named kB, MB and GB (WEB-U-185); a message naming KiB, MiB, GiB or TiB is another convention.
describe("WEB-U-201 one way to write a size", () => {
  it("names no binary unit in any catalogue", () => {
    const named = readdirSync(LOCALES)
      .filter((name) => name.endsWith(".json"))
      .flatMap((file) => {
        const { messages } = JSON.parse(
          readFileSync(join(LOCALES, file), "utf8"),
        ) as { messages: Record<string, string> };
        return Object.entries(messages)
          .filter(([, text]) => /\b[KMGT]iB\b/.test(text))
          .map(([key]) => `${file} ${key}`);
      });
    expect(named).toEqual([]);
  });
});

// TEST: WEB-U-554
// WEB-U-554 (18.3.0): a to-do's taken places agree in number with its limit, where the language marks it: "1 of 1
// place taken", never "1 of 1 places" (the stack's give-back step found it, 28 Nov 2026); Tamil also agrees with the
// count taken.
describe("WEB-U-554 one place in the claimed count", () => {
  const said = (code: string, count: number, limit: number) => {
    const messages = (
      JSON.parse(readFileSync(join(LOCALES, `${code}.json`), "utf8")) as {
        messages: Record<string, string>;
      }
    ).messages;
    return formatMessage(
      messages["channels.claimedOf"] ?? "",
      { count, limit },
      code,
    );
  };
  it("words one place in the singular and more in the plural", () => {
    expect(
      ["en", "es", "fr", "ta"].map((code) => [
        said(code, 1, 1),
        said(code, 1, 3),
        said(code, 2, 3),
      ]),
    ).toEqual([
      ["1 of 1 place taken", "1 of 3 places taken", "2 of 3 places taken"],
      [
        "1 de 1 lugar ocupado",
        "1 de 3 lugares ocupados",
        "2 de 3 lugares ocupados",
      ],
      ["1 sur 1 place prise", "1 sur 3 places prises", "2 sur 3 places prises"],
      [
        "1 இடத்தில் 1 இடம் எடுக்கப்பட்டது",
        "3 இடங்களில் 1 இடம் எடுக்கப்பட்டது",
        "3 இடங்களில் 2 இடங்கள் எடுக்கப்பட்டன",
      ],
    ]);
  });
});

/**
 * The scripts each language is written in, beside Latin (names, units, kept terms) and what every script shares
 * (digits, punctuation). A new language adds its own.
 */
const SCRIPTS: Readonly<Record<string, readonly string[]>> = {
  en: [],
  es: [],
  fr: [],
  ja: ["Han", "Hiragana", "Katakana"],
  ko: ["Hangul"],
  ms: [],
  ta: ["Tamil"],
  th: ["Thai"],
  vi: [],
  "zh-Hans": ["Han"],
};

/** The letters of `text` from a script that isn't one of `code`'s own. */
function strayLetters(code: string, text: string): string[] {
  const own = ["Latin", "Common", "Inherited", ...(SCRIPTS[code] ?? [])]
    .map((script) => `\\p{Script_Extensions=${script}}`)
    .join("");
  return text.match(new RegExp(`[^${own}]`, "gu")) ?? [];
}

const LOCALE_FILES = readdirSync(LOCALES).filter((name) =>
  name.endsWith(".json"),
);

// WEB-U-606: a translation holds no letters of another language's script, such as a Russian word in a Thai sentence.
describe("WEB-U-606 every catalogue keeps to its own script", () => {
  it.each(LOCALE_FILES)("%s", (name) => {
    const code = name.replace(/\.json$/, "");
    expect(SCRIPTS, "each language names its scripts").toHaveProperty(code);
    const { messages } = JSON.parse(
      readFileSync(join(LOCALES, name), "utf8"),
    ) as { messages: Record<string, string> };
    expect(
      Object.entries(messages).flatMap(([key, text]) => {
        const stray = strayLetters(code, text);
        return stray.length > 0 ? [`${key}: ${stray.join("")}`] : [];
      }),
    ).toEqual([]);
  });

  it("finds another script's letters, but not names, digits or punctuation", () => {
    expect(strayLetters("th", "งานนี้ принадлежит {owner}").join("")).toBe(
      "принадлежит",
    );
    expect(strayLetters("ko", "여기서你是谁")).toEqual(["你", "是", "谁"]);
    expect(strayLetters("th", "TensorQuay 18.5 — “งาน” 80 %")).toEqual([]);
    expect(strayLetters("ja", "データ、ー。漢字ひらがな")).toEqual([]);
  });

  // The script is right and the word wrong: it said "ask the teacher who owns it".
  it("asks a task's owner in Thai, not a teacher", () => {
    const thai = JSON.parse(readFileSync(join(LOCALES, "th.json"), "utf8")) as {
      messages: Record<string, string>;
    };
    expect(thai.messages["refuse.forbiddenNext"]).not.toContain("อาจารย์");
  });
});

// WEB-U-847: the line under a connector call sends the person to the Keys page, whose button must have the same name.
describe("WEB-U-847 a task and the Keys page have one word for a key", () => {
  it.each(LOCALE_FILES)("%s", (name) => {
    const { messages } = JSON.parse(
      readFileSync(join(LOCALES, name), "utf8"),
    ) as { messages: Record<string, string> };
    const said = (key: string) =>
      (messages[key] ?? "").replace("{connector}", "{name}").toLowerCase();
    expect(said("activity.connectorCredential")).toContain(
      said("credentials.addName"),
    );
    expect(said("activity.connectorCredentialRejected")).toContain(
      said("credentials.token"),
    );
    expect(said("credentials.addName")).not.toBe("");
    expect(said("credentials.token")).not.toBe("");
  });
});

// WEB-U-656: every language has each hand-back sentence and the panel's reconnecting line, each with the time where
// English has it. Its script and French spacing are WEB-U-606's and WEB-U-612's.
describe("WEB-U-656 the hand-back sentences in every language", () => {
  const timed = [
    "screen.noticeHandedBack",
    "screen.noticeHandedBackClosed",
    "screen.noticeHandedBackPageClosed",
    "screen.noticeHandedBackLost",
    "screen.noticeHandedBackEnvironment",
    "screen.noticeHandedBackStopped",
    "screen.noticeHandedBackAccess",
    "screen.noticeHandedBackBridgeLost",
    "screen.noticeHandedBackNewer",
  ];
  const untimed = [
    "screen.noticeHandedBackRestart",
    "screen.controlScreenAway",
    "screen.otherTabScreenAway",
  ];
  const files = readdirSync(LOCALES).filter((name) => name.endsWith(".json"));
  it("has all ten", () => expect(files).toHaveLength(10));
  it.each(files)("%s", (file) => {
    const code = file;
    const { messages } = JSON.parse(
      readFileSync(join(LOCALES, file), "utf8"),
    ) as { messages: Record<string, string> };
    for (const key of timed) {
      expect(messages[key], `${code} ${key}`).toBeTruthy();
      expect(messages[key], `${code} ${key}`).toContain("{time}");
    }
    for (const key of untimed) {
      expect(messages[key], `${code} ${key}`).toBeTruthy();
      expect(messages[key], `${code} ${key}`).not.toContain("{time}");
    }
  });
});

// WEB-U-649 (design note waiting-messages, 18.6.0): the waiting block's words are in every language, their plurals
// right, and the per-message lines it replaces are gone.
describe("WEB-U-649 the waiting block's words in every language", () => {
  const BLOCK = [
    "composer.waitingTitle",
    "composer.waitingGoes",
    "composer.waitingGoesHandBack",
    "composer.waitingFrom",
    "composer.stopAndSendNow",
    "composer.stoppedAndSent",
    "composer.sentNow",
    "composer.stoppedTurnsSent",
    "composer.editStillInBox",
    "composer.editAlreadySent",
    "composer.removeWaiting",
    "composer.editWaiting",
    "composer.editingWaiting",
    "composer.heldOthers",
  ];
  const GONE = [
    "composer.queuedSend",
    "composer.queuedSendBy",
    "composer.queuedSendHandBack",
    "composer.queuedSendByHandBack",
    "composer.sendNow",
  ];
  const messagesOf = (code: string) =>
    (
      JSON.parse(readFileSync(join(LOCALES, `${code}.json`), "utf8")) as {
        messages: Record<string, string>;
      }
    ).messages;

  it("has every new string in all ten catalogues, and none of the old lines", () => {
    expect(LOCALE_FILES).toHaveLength(10);
    for (const file of LOCALE_FILES) {
      const messages = messagesOf(file.replace(/\.json$/, ""));
      for (const key of BLOCK)
        expect(messages[key], `${file} ${key}`).toBeTypeOf("string");
      for (const key of GONE) expect(messages, file).not.toHaveProperty([key]);
    }
  });

  it("says one message and more in the plural", () => {
    const goes = (code: string, count: number) =>
      formatMessage(
        messagesOf(code)["composer.waitingGoes"] ?? "",
        { count },
        code,
      );
    const back = (code: string, count: number) =>
      formatMessage(
        messagesOf(code)["composer.waitingGoesHandBack"] ?? "",
        { count },
        code,
      );
    expect([
      goes("en", 1),
      goes("en", 2),
      back("en", 1),
      back("en", 3),
    ]).toEqual([
      "goes to the agent as one message when it finishes",
      "goes to the agent as 2 messages when it finishes",
      "goes as one message when you hand back the desktop",
      "goes as 3 messages when you hand back the desktop",
    ]);
    // Every language names the count when there is more than one.
    for (const file of LOCALE_FILES) {
      const code = file.replace(/\.json$/, "");
      expect(goes(code, 7), code).toContain("7");
      expect(back(code, 7), code).toContain("7");
    }
  });
});
