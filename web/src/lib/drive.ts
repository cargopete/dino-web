// Google's Picker, which lets a person choose files from their own Drive. With
// the drive.file scope the server can then read only the files picked here.

type Doc = { id: string; name: string };
type PickerData = { action: string; docs?: Doc[] };
/* eslint-disable @typescript-eslint/no-explicit-any -- Google's loader has no published types */
type Picker = any;

let loading: Promise<Picker> | null = null;

function loadPicker(): Promise<Picker> {
  loading ??= new Promise((resolve, reject) => {
    const script = document.createElement("script");
    script.src = "https://apis.google.com/js/api.js";
    script.async = true;
    script.onload = () => (window as any).gapi.load("picker", () => resolve((window as any).google.picker));
    script.onerror = () => {
      loading = null;
      reject(new Error("Google Drive could not be opened"));
    };
    document.head.appendChild(script);
  });
  return loading;
}

/** The files picked, or none if the picker was closed. */
export async function pickDriveFiles(options: { token: string; apiKey: string; appId: string; locale: string }): Promise<Doc[]> {
  const picker = await loadPicker();
  return new Promise((resolve) => {
    const view = new picker.DocsView(picker.ViewId.DOCS).setIncludeFolders(true).setSelectFolderEnabled(false);
    new picker.PickerBuilder()
      .addView(view)
      .enableFeature(picker.Feature.MULTISELECT_ENABLED)
      .setOAuthToken(options.token)
      .setDeveloperKey(options.apiKey)
      .setAppId(options.appId)
      .setLocale(options.locale)
      .setCallback((data: PickerData) => {
        if (data.action === picker.Action.PICKED) resolve(data.docs ?? []);
        else if (data.action === picker.Action.CANCEL) resolve([]);
      })
      .build()
      .setVisible(true);
  });
}
/* eslint-enable @typescript-eslint/no-explicit-any */
