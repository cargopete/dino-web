import type { Metadata, Viewport } from "next";
import { JetBrains_Mono, Onest, Space_Grotesk } from "next/font/google";
import "katex/dist/katex.min.css";
import "./globals.css";
import { LANG_SCRIPT } from "@/lib/lang";
import { TEXT_SIZE_SCRIPT } from "@/lib/textSizeScript";

// next/font downloads at build time and serves the files from this origin.
const sans = Space_Grotesk({ variable: "--font-space-grotesk", subsets: ["latin"] });
// Space Grotesk has no Cyrillic; Onest is a grotesk drawn for it.
const cyrillic = Onest({ variable: "--font-onest", subsets: ["latin", "cyrillic"] });
const mono = JetBrains_Mono({ variable: "--font-jetbrains-mono", subsets: ["latin", "cyrillic"] });

const TITLE = "Dino Web";
const DESCRIPTION = "A chat assistant that can search Google and read the pages it finds.";
// Icons are renamed when the artwork changes: iOS keeps a home-screen icon until its URL does.
const OG_IMAGE = { url: "/og-image-v2.png", width: 1200, height: 630, alt: "Dino Web" };

export const metadata: Metadata = {
  metadataBase: new URL("https://dino-web.online"),
  title: TITLE,
  description: DESCRIPTION,
  appleWebApp: { capable: true, title: TITLE, statusBarStyle: "default" },
  icons: { apple: "/apple-touch-icon-v2.png" },
  openGraph: { type: "website", url: "/", siteName: TITLE, title: TITLE, description: DESCRIPTION, images: [OG_IMAGE] },
  twitter: { card: "summary_large_image", title: TITLE, description: DESCRIPTION, images: [OG_IMAGE.url] },
};

export const viewport: Viewport = {
  // Lets the composer reach the bottom edge; it pads itself by the safe-area inset.
  viewportFit: "cover",
  themeColor: [
    { media: "(prefers-color-scheme: dark)", color: "#110A0D" },
    { media: "(prefers-color-scheme: light)", color: "#FBF1DD" },
  ],
};

export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    // The script below sets data-text-size on <html> before React hydrates.
    // A browser's translator rewrote Bulgarian replies it took for English ("цъбти"), and React
    // then streamed into the nodes it replaced, leaving half-words; Dancho answers in either language.
    <html lang="bg" translate="no" className={`${sans.variable} ${cyrillic.variable} ${mono.variable}`} suppressHydrationWarning>
      <head>
        <meta name="google" content="notranslate" />
        <script dangerouslySetInnerHTML={{ __html: LANG_SCRIPT }} />
        <script dangerouslySetInnerHTML={{ __html: TEXT_SIZE_SCRIPT }} />
      </head>
      <body>{children}</body>
    </html>
  );
}
