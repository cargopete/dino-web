-- What a person ate, by day, as dancho counted it. A day is saved whole, so a
-- correction replaces it rather than adding to it.
CREATE TABLE food_diary (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    position INTEGER NOT NULL,
    food TEXT NOT NULL,
    kcal REAL NOT NULL,
    protein REAL NOT NULL,
    carbs REAL NOT NULL,
    fat REAL NOT NULL,
    PRIMARY KEY (user_id, day, position)
);
