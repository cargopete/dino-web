-- What a project sets for every chat in it. A null model leaves the pick to each message.
ALTER TABLE projects ADD COLUMN description TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN default_model TEXT;
ALTER TABLE projects ADD COLUMN web_search INTEGER NOT NULL DEFAULT 1;
ALTER TABLE projects ADD COLUMN strict_grounding INTEGER NOT NULL DEFAULT 0;
ALTER TABLE projects ADD COLUMN starters TEXT NOT NULL DEFAULT '[]';
