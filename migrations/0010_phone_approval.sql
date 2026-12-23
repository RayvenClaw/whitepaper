-- A phone gets in only after its pairing was approved on the server's console (`whitepaper phone approve`).
-- Those paired before the port's key and protocol changed have to be paired again.
ALTER TABLE tokens ADD COLUMN phone_ok INTEGER NOT NULL DEFAULT 0;
