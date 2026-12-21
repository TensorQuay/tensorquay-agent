-- The copy a helper's fresh copy replaces (ADR-0034's rounds amendment, A3; GW-I-553). A helper brought back with a
-- fresh copy of its lead's files is moved onto it at once, while the copy is still being made; its old copy goes only
-- once the fresh one is ready, and the helper goes back to it if the fresh one fails. The copy's outcome reads this,
-- also after a restart, and clears it. Every existing workspace replaces nothing.
ALTER TABLE workspaces ADD COLUMN replaces_workspace uuid REFERENCES workspaces (id) ON DELETE SET NULL;
