import assert from "node:assert/strict";
import { test } from "node:test";
import { fillerForTool } from "./filler.ts";

test("a call says one moment only before a long search or making a file", () => {
  for (const name of ["web_search", "web_fetch", "news", "flight_prices", "hotel_prices", "cover_project_file", "view_project_page", "make_document", "make_slides", "make_spreadsheet", "add_to_document", "edit_document", "edit_slides", "generate_image", "edit_image"]) {
    assert.equal(fillerForTool(name), true, name);
  }
  for (const name of ["weather", "sofia_transport", "update_memory", "update_project_memory", "search_project", "search_project_chats", "read_project_file", "project_outline", "read_document", "list_project_files"]) {
    assert.equal(fillerForTool(name), false, name);
  }
});
