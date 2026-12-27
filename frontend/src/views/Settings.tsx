// The settings: their pages in groups, each with an address of its own (/settings/appearance).
import type { JSX } from "preact";
import { navigate } from "../router";
import { can, me } from "../session";
import { Head, Link } from "../ui";
import { AboutPage } from "./settings/about";
import { ApiPage, ProfilePage, SecurityPage } from "./settings/account";
import { InboxPage, NewPage, SharingPage, WritingPage } from "./settings/filing";
import { AppearancePage, DashboardPage, DocumentPage, ListPage, MenuPage } from "./settings/look";
import { ServerPage } from "./settings/server";

const GROUPS: {
  title: string;
  admin?: boolean;
  pages: [key: string, label: string, page: () => JSX.Element | null, perm?: string][];
}[] = [
  {
    title: "Interface",
    pages: [
      ["appearance", "Appearance", AppearancePage],
      ["menu", "Menu and start page", MenuPage],
      ["dashboard", "Dashboard", DashboardPage],
      ["list", "Document list", ListPage],
      ["document", "Document page", DocumentPage],
    ],
  },
  {
    title: "Documents",
    pages: [
      ["new", "New documents", NewPage, "add_document"],
      ["inbox", "Inbox and deadlines", InboxPage],
      ["writing", "Memos and letters", WritingPage, "add_document"],
      ["sharing", "Share links", SharingPage, "add_sharelink"],
    ],
  },
  {
    title: "Account",
    pages: [
      ["profile", "Profile", ProfilePage],
      ["security", "Security", SecurityPage],
      ["api", "API access", ApiPage],
    ],
  },
  { title: "Administration", admin: true, pages: [["server", "Server", ServerPage]] },
  { title: "whitepaper", pages: [["about", "About", AboutPage]] },
];

export default function Settings({ part }: { part?: string }) {
  // what an account may not do needs no settings
  const groups = GROUPS.filter((g) => !g.admin || me.value?.user.is_superuser).map((g) => ({
    ...g,
    pages: g.pages.filter(([, , , perm]) => !perm || can(perm)),
  }));
  const pages = groups.flatMap((g) => g.pages);
  const [key, , Page] = pages.find(([k]) => k === part) ?? pages[0];
  return (
    <>
      <Head title="Settings" />
      <div class="settings">
        <nav aria-label="Pages of the settings">
          {groups.map((g) => (
            <div class="group" key={g.title}>
              <small>{g.title}</small>
              {g.pages.map(([k, l]) => (
                <Link key={k} href={`/settings/${k}`} current={k === key}>
                  {l}
                </Link>
              ))}
            </div>
          ))}
        </nav>
        {/* the same on a phone, where the list would push everything else off the screen */}
        <select
          class="phone-only"
          aria-label="Page of the settings"
          value={key}
          onChange={(e) => navigate(`/settings/${e.currentTarget.value}`)}
        >
          {groups.map((g) => (
            <optgroup key={g.title} label={g.title}>
              {g.pages.map(([k, l]) => (
                <option key={k} value={k}>
                  {l}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
        <div class="pages">
          <Page key={key} />
        </div>
      </div>
    </>
  );
}
