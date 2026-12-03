BEGIN;

-- Every account has its own revision lock. The catalog starts empty.
CREATE FUNCTION model_catalog.initialize_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO model_catalog.revision (user_id) VALUES (NEW.id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER initialize_model_catalog
AFTER INSERT ON identity.users
FOR EACH ROW EXECUTE FUNCTION model_catalog.initialize_account();

COMMIT;
