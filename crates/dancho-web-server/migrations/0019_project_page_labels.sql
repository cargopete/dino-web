-- The page number a book prints, where it is not the page's place in the PDF.
-- Citations show the printed number and open the PDF at the place.
CREATE TABLE project_page_labels (
    project_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    page INTEGER NOT NULL,
    label TEXT NOT NULL,
    PRIMARY KEY (project_id, file_id, page),
    FOREIGN KEY (project_id, file_id) REFERENCES project_files(project_id, file_id) ON DELETE CASCADE
);
CREATE INDEX project_page_labels_by_label ON project_page_labels(project_id, file_id, label);
