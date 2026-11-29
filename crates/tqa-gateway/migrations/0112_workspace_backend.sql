-- Both sandbox backends side by side (ADR-0006's amendment of 29 Nov 2026): each workspace records where its tasks
-- run, because its storage follows the backend (a host folder on Docker, an ext4 image on microVMs) and several tasks
-- use it in turn. Fixed when the workspace is made; a fork or a helper's copy takes its source's.
--
-- An existing workspace takes the backend its tasks recorded (every conversation has one, migration 0004; one
-- install ran one backend, so they agree). A workspace no task has used yet stays NULL here: the gateway fills it
-- with its configured backend before it serves, since only the configuration knows that.
ALTER TABLE workspaces ADD COLUMN backend text CHECK (backend IN ('docker', 'firecracker'));
UPDATE workspaces w SET backend = c.backend FROM conversations c WHERE c.workspace_id = w.id;

-- Where new workspaces run, as an administrator chose it on Settings › Environments; NULL: the configuration's
-- `[runtime] backend`. One versioned row, written by administrators only, audited under `sandboxes`.
CREATE TABLE sandbox_backend_settings (
    id smallint PRIMARY KEY CHECK (id = 1),
    default_backend text CHECK (default_backend IN ('docker', 'firecracker')),
    version bigint NOT NULL DEFAULT 0 CHECK (version >= 0),
    updated_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO sandbox_backend_settings (id) VALUES (1);
