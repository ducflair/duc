-- Save the 3D viewer's Studio presentation settings with each viewer state.
BEGIN IMMEDIATE;

ALTER TABLE model_viewer_state ADD COLUMN studio_active INTEGER NOT NULL DEFAULT 0;
ALTER TABLE model_viewer_state ADD COLUMN studio_environment TEXT NOT NULL DEFAULT 'studio';
ALTER TABLE model_viewer_state ADD COLUMN studio_env_intensity REAL NOT NULL DEFAULT 1.0;
ALTER TABLE model_viewer_state ADD COLUMN studio_env_rotation REAL NOT NULL DEFAULT 0.0;
ALTER TABLE model_viewer_state ADD COLUMN studio_high_res_environment INTEGER NOT NULL DEFAULT 0;
ALTER TABLE model_viewer_state ADD COLUMN studio_background TEXT NOT NULL DEFAULT 'transparent';
ALTER TABLE model_viewer_state ADD COLUMN studio_tone_mapping TEXT NOT NULL DEFAULT 'neutral';
ALTER TABLE model_viewer_state ADD COLUMN studio_exposure REAL NOT NULL DEFAULT 1.0;
ALTER TABLE model_viewer_state ADD COLUMN studio_texture_mapping TEXT NOT NULL DEFAULT 'parametric';
ALTER TABLE model_viewer_state ADD COLUMN studio_shadow_intensity REAL NOT NULL DEFAULT 0.5;
ALTER TABLE model_viewer_state ADD COLUMN studio_shadow_softness REAL NOT NULL DEFAULT 0.2;
ALTER TABLE model_viewer_state ADD COLUMN studio_ao_intensity REAL NOT NULL DEFAULT 0.5;

PRAGMA user_version = 4000004;
COMMIT;
