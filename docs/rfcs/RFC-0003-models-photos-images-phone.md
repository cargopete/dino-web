# RFC-0003: model picker, photos in, image generation, phone, plan usage

Builds on RFC-0001 and RFC-0002. Same conventions: JSON bodies, RFC 3339
times, `{ error, code }` on failure.

## Models

`GET /api/models` (signed in) returns the models a person may choose:

```json
[{ "key": "qwen3.7-plus", "name": "Qwen 3.7 Plus", "vision": true, "default": true }, ...]
```

The list, in order: `qwen3.7-plus` (default, vision), `qwen3.8-max` (vision),
`qwen3.7-max`, `deepseek-v4-pro`, `glm-5.3`.

`POST /api/chats/{id}/messages` body gains `model?: string`. Absent means the
default. Unknown model: 400 `unknown_model`. A chat's history carries across a
model change. `Message` gains `model: string | null`, set on assistant messages.

## Photos in

`POST /api/uploads` with the raw image as the body and `Content-Type` one of
`image/jpeg`, `image/png`, `image/webp`. At most 5 MB. Returns
`{ id, url, media_type }`. The client resizes to at most 1600 px on the long
side and sends JPEG before uploading.

The message body gains `images?: string[]`, upload ids, at most 4, each owned
by the sender. With images, the model must have `vision`, or 400
`model_cannot_see`. An image may be sent with empty `content`.

`GET /api/files/{id}` serves an upload or a generated image to its owner (and
to admins). `url` in every response is absolute to the API
(`https://api.dancho.online/api/files/{id}`), so `<img src>` works from the
frontend; the session cookie goes with it because the two are the same site.

`Message` gains `images: [{ id, url }]`: the photos a user sent, or the images
an assistant reply generated.

## Image generation and editing

Two tools the model may call:

- `generate_image { prompt }`: a new 1024×1024 picture.
- `edit_image { prompt, image }`: `image` is the id of a photo the person sent
  or an image generated earlier in this chat.

The model is told the ids of attached photos in the user turn, and the id of
each image it generates. Results are downloaded and kept on the server.

New stream event, during a reply:

| event | data | meaning |
|---|---|---|
| `image` | `{ id, url, prompt }` | an image was generated; show it in the reply |

The `tool` event's `input` for these tools is `{ prompt }` (and `image` for
edits). The `tool_done` summary says what happened.

Images have their own daily allowance, `DANCHO_WEB_DAILY_IMAGES` (default 10).
When it is spent, the tool fails with a message the model passes on.
`GET /api/me` `usage` gains `images_used` and `images_limit`.

## Plan usage (admin)

`GET /api/admin/usage`:

```json
{
  "serper": { "balance": 2499 } | null,
  "qwen": {
    "today": [{ "model": "qwen3.7-plus", "replies": 3, "input_tokens": 0, "output_tokens": 0 }],
    "month": [ ... same ... ]
  },
  "images": { "today": 0, "month": 0 },
  "quota_exhausted": { "at": "...", "error": "..." } | null,
  "console_url": "https://bailian.console.aliyun.com/"
}
```

`quota_exhausted` is the most recent reply that failed with Alibaba's
"quota exhausted" error in the last 7 days. No documented API returns the Token
Plan's remaining balance, so the console link is the honest answer for that.

## Phone (frontend only)

- Web app manifest, icons (192, 512, maskable, Apple touch), `display:
  standalone`, theme colours from the palette, so it installs to the home screen.
- A microphone button in the composer using the browser's speech recognition
  (`SpeechRecognition` / `webkitSpeechRecognition`), language `bg-BG` or
  `en-US` from the toggle. Dictated text goes into the composer for the person
  to send. Hidden when the browser has none.
