import type MiniSearch from "minisearch";

export type Section = {
  id: number;
  url: string;
  kind: "guide" | "api" | "release" | "schema";
  page: string;
  heading: string;
  path: string;
  crumb: string;
  text: string;
};
export type Hit = Section & { score: number; more: number };

export function createIndex(sections: Section[]): MiniSearch<Section>;
export function find(index: MiniSearch<Section>, query: string, options?: { limit?: number; perPage?: number }): Hit[];
export function sentence(text: string, query: string, max?: number): string;
