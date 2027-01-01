/**
 * What an Unlimited Tokens per team is stored as: the most the gateway takes (`MAX_TEAM_TOKENS`), a number no team reaches.
 * It is never shown as a number.
 */
export const UNLIMITED_TOKENS = 1_000_000_000_000_000;

export const isUnlimited = (tokens: number) => tokens >= UNLIMITED_TOKENS;
