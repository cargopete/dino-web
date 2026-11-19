// A voice call may say "момент" / "one moment" only as one of these starts.
// Anything quicker, including a pause while the model thinks, stays quiet.

const SLOW = new Set([
  "web_search",
  "web_fetch",
  "news",
  "flight_prices",
  "hotel_prices",
  "cover_project_file",
  "view_project_page",
  "make_document",
  "make_slides",
  "make_spreadsheet",
  "add_to_document",
  "edit_document",
  "edit_slides",
  "generate_image",
  "edit_image",
]);

/** Whether starting this tool is slow enough to say "one moment" on a call. */
export function fillerForTool(name: string): boolean {
  return SLOW.has(name);
}
