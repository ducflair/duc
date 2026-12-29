-- Save the surface finish that Studio gives parts without a render material.
BEGIN IMMEDIATE;

ALTER TABLE model_viewer_state ADD COLUMN studio_metalness REAL NOT NULL DEFAULT 0.0;
ALTER TABLE model_viewer_state ADD COLUMN studio_roughness REAL NOT NULL DEFAULT 0.4;

PRAGMA user_version = 4000005;
COMMIT;
