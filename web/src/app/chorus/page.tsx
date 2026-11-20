import { Chorus } from "@/components/Chorus";
import { I18nProvider } from "@/lib/i18n";

export default function ChorusPage() {
  return (
    <I18nProvider>
      <Chorus />
    </I18nProvider>
  );
}
