import { Admin } from "@/components/Admin";
import { I18nProvider } from "@/lib/i18n";

export default function AdminPage() {
  return (
    <I18nProvider>
      <Admin />
    </I18nProvider>
  );
}
