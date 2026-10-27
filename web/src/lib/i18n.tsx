"use client";

import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";

export type Lang = "en" | "bg";

const en = {
  newChat: "New chat",
  chats: "Chats",
  nothingYet: "Nothing yet.",
  untitled: "Untitled",
  openList: "Open chat list",
  closeList: "Close chat list",
  footer: "Searches Google · reads pages",
  error: "Error",
  dismiss: "Dismiss",
  chatUnavailable: "Chat unavailable",
  chatTitle: "Chat title",
  rename: "Rename",
  delete: "Delete",
  confirmDelete: (title: string) => `Delete "${title}"? This cannot be undone.`,
  heroTitle: "Ask anything. It reads the web first.",
  heroBody: "Answers come with the pages they were drawn from, numbered, so you can check them.",
  examples: [
    { kicker: "News", prompt: "What happened in the news today? Give me the five biggest stories." },
    { kicker: "Travel", prompt: "Plan three relaxed days in Lisbon in November, with food stops." },
    { kicker: "Recipes", prompt: "A weeknight shakshuka for two, with what to swap if I have no peppers." },
    { kicker: "Explain", prompt: "How do noise-cancelling headphones actually work?" },
  ],
  message: "Message",
  placeholder: "Ask anything",
  send: "Send",
  stop: "Stop",
  hint: "Enter to send · Shift+Enter for a new line",
  searching: "Searching Google for",
  searched: "Searched Google for",
  reading: "Reading",
  read: "Read",
  running: (name: string) => `Running ${name}`,
  ran: (name: string) => `Ran ${name}`,
  done: "done",
  failed: "failed",
  working: "Working",
  thinking: "Thinking",
  replyFailed: "Reply failed",
  stopped: "Stopped",
  sources: "Sources",
  connectionClosed: "The connection closed before the reply finished.",
  networkError: "Network error",
  loadFailed: "Could not load chats",
  startFailed: "Could not start a chat",
  renameFailed: "Rename failed",
  deleteFailed: "Delete failed",
  signInTitle: "Sign in to start chatting.",
  signInBody: "dancho answers everyday questions and reads the web to check itself. Your chats are kept under your account.",
  signIn: "Sign in",
  createAccount: "Create account",
  username: "Username",
  password: "Password",
  signupCode: "Sign-up code",
  toCreate: "New here? Create an account",
  toSignIn: "Already have an account? Sign in",
  signOut: "Sign out",
  account: "Account",
  authErrors: {
    invalid_username: "A username is 3 to 32 letters, digits, dots, dashes or underscores.",
    weak_password: "A password needs at least 8 characters.",
    username_taken: "That username is taken.",
    bad_credentials: "Wrong username or password.",
    rate_limited: "Too many attempts. Wait a few minutes and try again.",
    bad_code: "That sign-up code is not right.",
  } as Record<string, string>,
  serverDown: "dancho's server cannot be reached right now. Please try again in a little while.",
  dailyLimit: (limit: number) => `You have used today's ${limit} messages. The allowance resets at midnight UTC.`,
  usage: (used: number, limit: number) => `${used} of ${limit} messages today`,
  language: "Language",
  privacy: "Privacy",
  consentLead: "Your conversations are kept.",
  consentBody:
    "dancho stores your account and every conversation in full, including the searches it runs and the pages it reads, and any feedback you give. The operator reviews conversations to check that dancho behaves correctly and to improve it. To answer you, your messages are sent to Alibaba Cloud (Singapore), and search queries to Serper and Google. Your data is kept until you delete your account, which you can do at any time from the menu; that removes everything.",
  contact: (email: string) => `Contact: ${email}`,
  accept: "Accept",
  decline: "Decline",
  declined: "dancho cannot be used without agreeing to this.",
  consentRequired: "Agree to how conversations are kept before sending messages.",
  deleteAccount: "Delete account",
  confirmDeleteAccount: "Delete your account? This removes all your chats and cannot be undone.",
  deleteAccountFailed: "Could not delete the account",
  admin: "Admin",
  goodAnswer: "Good answer",
  badAnswer: "Bad answer",
  whatWentWrong: "What went wrong? (optional)",
  thanks: "Thanks",
  feedbackFailed: "Not saved",
  model: "Model",
  seesPhotos: "sees photos",
  switchedModel: (name: string) => `Switched to ${name}, which can see photos.`,
  attach: "Add photos or files",
  removePhoto: "Remove photo",
  uploading: "Uploading",
  photo: (n: number) => `Photo ${n}`,
  photoLimit: "Up to 4 photos per message.",
  uploadFailed: "The photo could not be uploaded.",
  photoTooBig: "That photo is too large.",
  unreadable: "That file could not be read as a picture.",
  sendErrors: {
    model_cannot_see: "This model cannot see photos, and this chat has some. Pick one that does.",
    unknown_model: "That model is no longer offered. Pick another.",
  } as Record<string, string>,
  dictate: "Dictate",
  stopDictating: "Stop dictating",
  micDenied: "Microphone access was refused.",
  compare: "Compare",
  secondModel: "Second model",
  versus: "vs",
  compareHint: "Goes to both models, in a new chat. Counts as two messages.",
  compareNoVision: "Only one model can see photos, so a comparison cannot include them.",
  compareErrors: {
    same_model: "Pick two different models.",
    unknown_model: "One of those models is no longer offered. Pick another.",
    model_cannot_see: "Both models must see photos. Pick two that do.",
  } as Record<string, string>,
  compareLimit: "A comparison counts as two messages, and fewer than two are left today. The allowance resets at midnight UTC.",
  drawing: "Drawing",
  drew: "Drew",
  editingImage: "Editing the image",
  editedImage: "Edited the image",
  writingDocument: "Writing the document",
  wroteDocument: "Wrote the document",
  makingSlides: "Making the slides",
  madeSlides: "Made the slides",
  wordDocument: "Word document",
  presentation: "Presentation",
  generatedImage: "Generated image",
  download: "Download",
  saveAsPdf: "Save as PDF",
  readAloud: "Read aloud",
  stopReading: "Stop reading",
  imageUsage: (used: number, limit: number) => `${used} of ${limit} images today`,
  removeFile: "Remove file",
  fileLimit: "Up to 3 files per message.",
  fileTooBig: "That file is larger than 10 MB.",
  notSupported: "Only PDF and Word (.docx) files can be added.",
  fileUploadFailed: "The file could not be uploaded.",
  pdfDocument: "PDF document",
  memory: "Memory",
  memoryLead: "dancho remembers a few things about you to help, and reads this note in every chat.",
  memoryEmpty: "Nothing remembered yet.",
  memoryCount: (n: number) => `${n.toLocaleString("en")} / 2,000`,
  memoryLoadFailed: "The note could not be loaded.",
  memoryTooLong: "The note can be at most 2,000 characters.",
  save: "Save",
  clear: "Clear",
  close: "Close",
  saved: "Saved",
  notSaved: "Not saved",
  remembering: "Remembering",
  remembered: "Remembered",
};

export type Strings = typeof en;

const bg: Strings = {
  newChat: "Нов чат",
  chats: "Чатове",
  nothingYet: "Все още нищо.",
  untitled: "Без заглавие",
  openList: "Отвори списъка с чатове",
  closeList: "Затвори списъка с чатове",
  footer: "Търси в Google · чете страници",
  error: "Грешка",
  dismiss: "Затвори",
  chatUnavailable: "Чатът не е достъпен",
  chatTitle: "Заглавие на чата",
  rename: "Преименувай",
  delete: "Изтрий",
  confirmDelete: (title: string) => `Да изтрия ли „${title}“? Това не може да се отмени.`,
  heroTitle: "Питай каквото и да е. Първо чете в мрежата.",
  heroBody: "Отговорите идват с номерираните страници, от които са взети, за да можеш да ги провериш.",
  examples: [
    { kicker: "Новини", prompt: "Какво се случи днес в новините? Дай ми петте най-важни истории." },
    { kicker: "Пътуване", prompt: "Планирай три спокойни дни в Пловдив през ноември, с места за хапване." },
    { kicker: "Рецепти", prompt: "Баница за неделна закуска: рецепта и с какво да заменя сиренето, ако нямам." },
    { kicker: "Обясни", prompt: "Как всъщност работят слушалките с шумопотискане?" },
  ],
  message: "Съобщение",
  placeholder: "Питай каквото и да е",
  send: "Изпрати",
  stop: "Спри",
  hint: "Enter за изпращане · Shift+Enter за нов ред",
  searching: "Търся в Google за",
  searched: "Потърсих в Google за",
  reading: "Чета",
  read: "Прочетох",
  running: (name: string) => `Изпълнявам ${name}`,
  ran: (name: string) => `Изпълних ${name}`,
  done: "готово",
  failed: "неуспешно",
  working: "Работя",
  thinking: "Размишлява",
  replyFailed: "Отговорът не успя",
  stopped: "Спряно",
  sources: "Източници",
  connectionClosed: "Връзката прекъсна, преди отговорът да завърши.",
  networkError: "Мрежова грешка",
  loadFailed: "Чатовете не се заредиха",
  startFailed: "Чатът не можа да започне",
  renameFailed: "Преименуването не успя",
  deleteFailed: "Изтриването не успя",
  signInTitle: "Влез, за да започнеш.",
  signInBody: "dancho отговаря на всекидневни въпроси и проверява в мрежата. Чатовете ти се пазят в профила ти.",
  signIn: "Вход",
  createAccount: "Създай профил",
  username: "Потребителско име",
  password: "Парола",
  signupCode: "Код за регистрация",
  toCreate: "Нов си? Създай профил",
  toSignIn: "Вече имаш профил? Влез",
  signOut: "Изход",
  account: "Профил",
  authErrors: {
    invalid_username: "Потребителското име е от 3 до 32 латински букви, цифри, точки, тирета или долни черти.",
    weak_password: "Паролата трябва да е поне 8 знака.",
    username_taken: "Това потребителско име е заето.",
    bad_credentials: "Грешно потребителско име или парола.",
    rate_limited: "Твърде много опити. Изчакай няколко минути и опитай пак.",
    bad_code: "Кодът за регистрация не е верен.",
  },
  serverDown: "Сървърът на dancho не отговаря в момента. Опитай отново след малко.",
  dailyLimit: (limit: number) => `Използва днешните си ${limit} съобщения. Лимитът се подновява в полунощ UTC.`,
  usage: (used: number, limit: number) => `${used} от ${limit} съобщения днес`,
  language: "Език",
  privacy: "Поверителност",
  consentLead: "Разговорите ти се пазят.",
  consentBody:
    "dancho съхранява профила ти и всеки разговор изцяло, включително търсенията, които прави, и страниците, които чете, както и оценките, които даваш. Операторът преглежда разговорите, за да провери дали dancho работи правилно и да го подобрява. За да ти отговори, съобщенията ти се изпращат до Alibaba Cloud (Сингапур), а търсенията до Serper и Google. Данните ти се пазят, докато не изтриеш профила си, което можеш да направиш по всяко време от менюто; това премахва всичко.",
  contact: (email: string) => `Контакт: ${email}`,
  accept: "Приемам",
  decline: "Отказвам",
  declined: "dancho не може да се използва без съгласието ти.",
  consentRequired: "Приеми как се пазят разговорите, преди да пишеш.",
  deleteAccount: "Изтрий профила",
  confirmDeleteAccount: "Да изтрия ли профила ти? Това премахва всички чатове и не може да се отмени.",
  deleteAccountFailed: "Профилът не можа да бъде изтрит",
  admin: "Админ",
  goodAnswer: "Добър отговор",
  badAnswer: "Лош отговор",
  whatWentWrong: "Какво не беше наред? (по желание)",
  thanks: "Благодаря",
  feedbackFailed: "Не се запази",
  model: "Модел",
  seesPhotos: "вижда снимки",
  switchedModel: (name: string) => `Превключих на ${name}, който вижда снимки.`,
  attach: "Добави снимки или файлове",
  removePhoto: "Махни снимката",
  uploading: "Качва се",
  photo: (n: number) => `Снимка ${n}`,
  photoLimit: "До 4 снимки в едно съобщение.",
  uploadFailed: "Снимката не можа да се качи.",
  photoTooBig: "Снимката е твърде голяма.",
  unreadable: "Файлът не може да се прочете като снимка.",
  sendErrors: {
    model_cannot_see: "Този модел не вижда снимки, а в този чат има. Избери друг, който вижда.",
    unknown_model: "Този модел вече не се предлага. Избери друг.",
  },
  dictate: "Диктувай",
  stopDictating: "Спри диктовката",
  micDenied: "Достъпът до микрофона е отказан.",
  compare: "Сравни",
  secondModel: "Втори модел",
  versus: "срещу",
  compareHint: "Отива и до двата модела, в нов чат. Брои се за две съобщения.",
  compareNoVision: "Само един модел вижда снимки, затова сравнението не може да ги включва.",
  compareErrors: {
    same_model: "Избери два различни модела.",
    unknown_model: "Един от моделите вече не се предлага. Избери друг.",
    model_cannot_see: "И двата модела трябва да виждат снимки. Избери два, които виждат.",
  },
  compareLimit: "Сравнението се брои за две съобщения, а за днес ти остават по-малко от две. Лимитът се подновява в полунощ UTC.",
  drawing: "Рисувам",
  drew: "Нарисувах",
  editingImage: "Редактирам изображението",
  editedImage: "Редактирах изображението",
  writingDocument: "Пиша документа",
  wroteDocument: "Написах документа",
  makingSlides: "Правя презентацията",
  madeSlides: "Направих презентацията",
  wordDocument: "Документ на Word",
  presentation: "Презентация",
  generatedImage: "Генерирано изображение",
  download: "Изтегли",
  saveAsPdf: "Запази като PDF",
  readAloud: "Прочети на глас",
  stopReading: "Спри четенето",
  imageUsage: (used: number, limit: number) => `${used} от ${limit} изображения днес`,
  removeFile: "Махни файла",
  fileLimit: "До 3 файла в едно съобщение.",
  fileTooBig: "Файлът е по-голям от 10 MB.",
  notSupported: "Може да се добавят само PDF и Word (.docx) файлове.",
  fileUploadFailed: "Файлът не можа да се качи.",
  pdfDocument: "PDF документ",
  memory: "Памет",
  memoryLead: "dancho запомня някои неща за теб, за да ти помага, и чете тази бележка във всеки чат.",
  memoryEmpty: "Все още нищо не е запомнено.",
  memoryCount: (n: number) => `${n} / 2000`,
  memoryLoadFailed: "Бележката не се зареди.",
  memoryTooLong: "Бележката може да е най-много 2000 знака.",
  save: "Запази",
  clear: "Изчисти",
  close: "Затвори",
  saved: "Запазено",
  notSaved: "Не се запази",
  remembering: "Запомням",
  remembered: "Запомних",
};

const STRINGS: Record<Lang, Strings> = { en, bg };
const KEY = "dancho.lang";
// The server names a fresh chat this until its first reply retitles it.
const SERVER_DEFAULT_TITLE = "New chat";

type I18n = { lang: Lang; setLang: (lang: Lang) => void; t: Strings; chatTitle: (title: string) => string };

const I18nContext = createContext<I18n | null>(null);

function initialLang(): Lang {
  try {
    const stored = localStorage.getItem(KEY);
    if (stored === "en" || stored === "bg") return stored;
  } catch {}
  return navigator.language.toLowerCase().startsWith("bg") ? "bg" : "en";
}

export function I18nProvider({ children }: { children: React.ReactNode }) {
  const [lang, setLangState] = useState<Lang>("en");

  useEffect(() => {
    // Read after mount: the page is prerendered, and storage only exists here.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setLangState(initialLang());
  }, []);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  const setLang = useCallback((next: Lang) => {
    setLangState(next);
    try {
      localStorage.setItem(KEY, next);
    } catch {}
  }, []);

  const value = useMemo<I18n>(() => {
    const t = STRINGS[lang];
    return {
      lang,
      setLang,
      t,
      chatTitle: (title) => (!title ? t.untitled : title === SERVER_DEFAULT_TITLE ? t.newChat : title),
    };
  }, [lang, setLang]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18n {
  const value = useContext(I18nContext);
  if (!value) throw new Error("useI18n outside I18nProvider");
  return value;
}
