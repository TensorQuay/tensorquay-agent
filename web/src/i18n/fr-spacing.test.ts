import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { catalogue, translator } from "./translate";

const file: unknown = JSON.parse(
  readFileSync(join("src", "i18n", "locales", "fr.json"), "utf8"),
);
const fr = (file as { messages: Record<string, string> }).messages;
const french = translator("fr", catalogue(file));

const NB = " ";
const THIN = " ";

/** Code, addresses and names keep their own marks: "https://", "sha256:…", "name:tag", "host:80", "[fd00::5]", and a key in JSON. */
const OWN = /https?:\/\/|"\w+":|[\w\]]:+(?=[\w…])|Authorization:/g;

/** Where a French message has an ordinary space, a wrong one or none at a mark that asks for a no-break space. */
function loose(message: string): string[] {
  const text = message.replace(OWN, (own) => own.replaceAll(":", "_"));
  const found: string[] = [];
  for (const match of text.matchAll(/(^|[^])([:;!?»%])/g)) {
    const [pair, before = "", mark = ""] = match;
    if (before !== (";!?".includes(mark) ? THIN : NB)) found.push(pair);
  }
  for (const match of text.matchAll(/«([^]|$)/g))
    if (match[1] !== NB) found.push(match[0]);
  return found;
}

// French puts a space before : ; ! ? % and inside « », and the line must not break there: with an ordinary space a mark
// stood alone at the start of the next line ("Envoi quand l'agent aura terminé" / ":"). The catalogue had 438 such texts,
// and 12 with one before %.
describe("WEB-U-612 French keeps its marks beside their words", () => {
  it("writes a no-break space at every mark of the French catalogue", () => {
    const texts = Object.entries(fr).flatMap(([key, message]) =>
      loose(message).map((what) => `${key}: ${JSON.stringify(what)}`),
    );
    expect(texts).toEqual([]);
  });

  it("finds an ordinary space, a wide one for a narrow one and a missing one, but leaves code and addresses", () => {
    expect(loose("Terminé : oui")).toEqual([" :"]);
    expect(loose("Terminé: oui")).toEqual(["é:"]);
    expect(loose(`Prêt${NB}?`)).toEqual([`${NB}?`]);
    expect(loose("« Oui »")).toEqual([" »", "« "]);
    expect(loose("{: son site")).toEqual(["{:"]);
    expect(loose("à 80 % du modèle")).toEqual([" %"]);
    expect(loose('par exemple {"temperature": 0.2}')).toEqual([]);
    expect(loose('Le nom "x" : oui')).toEqual([" :"]);
    expect(
      loose(
        `L’adresse https:// (sha256:…, nom:latest, [fd00::5]:80)${NB}: «${NB}Authorization: Bearer${NB}»${THIN};`,
      ),
    ).toEqual([]);
  });

  it("gives the page the no-break spaces, in a sentence and in a choice within one", () => {
    expect(french("composer.removeWaiting", { text: "Bonjour" })).toBe(
      `Retirer${NB}: Bonjour`,
    );
    expect(french("models.jsonObject")).toBe(
      'Saisissez un objet JSON, par exemple {"temperature": 0.2}.',
    );
    expect(french("clone.fetchFailed", { reason: "io" })).toBe(
      `Impossible de récupérer les fichiers de l’espace de travail${NB}: ils n’ont pas pu être téléchargés`,
    );
  });
});
