# dancho web roadmap

dancho web is a chat for the family and for Petko's learning, not a public
product. Everything here runs on the one Alibaba Token Plan key and the one
Serper key unless it says otherwise.

What the plan offers, checked 2026-10-27 against
`/compatible-mode/v1/models`: chat models `qwen3.7-plus`, `qwen3.7-max`,
`qwen3.8-max`, `qwen3.8-flash`, `qwen3.6-flash`, `deepseek-v4-pro`,
`deepseek-v4.1-flash`, `glm-5.3`, `glm-5.2`; image models
`qwen-image-3.0-pro`, `wan2.7-image`, `wan2.7-image-pro`; audio models
`qwen-audio-3.0-asr-flash`, `qwen-audio-3.0-tts-plus`,
`qwen-audio-3.0-realtime-plus`; video `wan3.0-video`.

## Done

- Chat with streaming replies, Google search through Serper, page reading,
  numbered citations.
- English and Bulgarian, Cyrillic type.
- Username and password accounts, sessions renewed while in use, a daily
  message allowance.
- Privacy notice with accept or decline, account deletion.
- Full traces of every reply, thumbs up or down with comments, an admin view
  with a JSONL export.

## Done since (RFC-0003 and after)

- Model picker, photos in, image drawing and editing, installable on the phone
  with voice input, plan usage in the admin view.
- Save any answer as PDF (the browser's own print to PDF).
- Documents (`.docx`) and slides (`.pptx`) from an outline the model writes,
  built by `deploy/docgen.py` with python-docx and python-pptx; pictures from
  the chat can go in either.
- Nightly backups of the database and images to the Helsinki box, with a
  write-only key, 14 days of database snapshots.
- Files in (RFC-0004): PDFs and Word files sent with a message, their text read
  by `deploy/extract.py` (pypdf, python-docx) and given to the model.
- Memory (RFC-0004): a short note per person in every chat's instructions,
  kept by the model through `update_memory` and editable in the Memory panel.
- Read aloud with the device's own voices (no server speech: the plan's TTS
  model refused every documented request shape on 2026-10-27).
- Compare (RFC-0005): one question to two models at once, side by side, in its
  own chat; traces are now keyed per answer (migration 0006).

## Was "Now" (RFC-0003), all done

1. **Model picker.** Choose the model per message from the plan's chat models.
   A chat keeps its history when the model changes.
2. **On the phone properly.** Installable to the home screen (web app manifest,
   icons, standalone display). A microphone button using the browser's own
   speech recognition, in the chosen language; hidden where the browser has
   none (Brave, some desktop browsers).
3. **Photos in.** Attach up to four photos to a message, resized on the phone
   before upload. Only models that can see are offered while photos are attached.
4. **Image generation and editing.** `generate_image` and `edit_image` tools on
   `qwen-image-3.0-pro`, a separate daily image allowance, results kept on the
   server rather than on Alibaba's expiring links.
5. **Plan usage in the admin view.** Serper's live balance; Qwen tokens, replies
   and images today and this month by model, from the traces; the last
   "quota exhausted" refusal if there was one; a link to the Token Plan console
   for the exact remaining balance, which no documented API returns.

## Next

6. **Download any answer as PDF.** The cheap first step towards documents.
7. **Documents.** Ask for a letter, a CV, a plan, and get a `.docx` back.
   Cyrillic fonts embedded.
8. **Slides.** Ask for a presentation, get a `.pptx` (or a PDF deck). Probably
   generated from a structured outline the model writes, laid out by the server,
   rather than the model writing slide XML.
9. **Server-side speech recognition** with `qwen-audio-3.0-asr-flash`, so voice
   works in every browser. The compatible-mode request shape returned `{}` and
   400 in three tries on 2026-10-27; needs the documented request format first.
10. **Read answers aloud** with `qwen-audio-3.0-tts-plus`.

## Later, for learning

11. **Eval replay.** Take every thumbs-down question from the export and run it
    against each model; compare answers side by side in the admin view.
12. **Model comparison mode.** Send one question to two models and show both.
13. **Files in.** PDFs and documents attached to a message, read by the model.
14. **Memory.** A short note per person that dancho keeps and they can see and
    edit (their city, their language, what they cook).
15. **Backups.** Nightly copy of the database to the Helsinki box.
16. **Video.** `wan3.0-video` for short clips, if the image tools get used.
