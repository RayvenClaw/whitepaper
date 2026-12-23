-- A token made for a phone with its own key (src/phone.rs): accepted only on the phone port, over a
-- connection made with that key. NULL: an ordinary token, accepted only on the general port.
ALTER TABLE tokens ADD COLUMN phone_key TEXT;   -- SHA-256 of the phone's public key, hex
ALTER TABLE tokens ADD COLUMN phone_name TEXT;
CREATE INDEX tokens_phone ON tokens(phone_key) WHERE phone_key IS NOT NULL;
