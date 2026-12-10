-- Additive migration: allow optional Google AI Studio (GEMINI) provider in model_releases
-- alongside local OLLAMA and deterministic MOCK providers.

ALTER TABLE model_releases
    DROP CONSTRAINT IF EXISTS model_releases_provider_check;

ALTER TABLE model_releases
    ADD CONSTRAINT model_releases_provider_check
    CHECK (provider IN ('MOCK', 'OLLAMA', 'GEMINI'));
