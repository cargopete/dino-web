-- The model a reply was asked of, when another answered in its place.
ALTER TABLE messages ADD COLUMN instead_of TEXT;
