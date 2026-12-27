// How the web interface looks and what it shows: everything here is kept with the account.
import { type DateFormat, formatDay, formatTime, type TimeFormat } from "../../dates";
import { Icon } from "../../icons";
import { groups, orderedViews, SETTINGS } from "../../menu";
import {
  type Appearance,
  arrange,
  COLUMNS,
  type Column,
  columnsOf,
  DEFAULTS,
  type Panel,
  prefs,
  SECTIONS,
  type Section,
} from "../../prefs";
import { customFields, dashboardViews, savedViews, setDashboardViews } from "../../session";
import { setAppearance, setTheme, theme } from "../../theme";
import { attempt, Link, PAGE_SIZES, Seg } from "../../ui";
import { Arrange, Card, Pick, Rows, Switch, set } from "./parts";

const ACCENTS: [Appearance["accent"], string][] = [
  ["teal", "Teal"],
  ["green", "Green"],
  ["blue", "Blue"],
  ["indigo", "Indigo"],
  ["purple", "Purple"],
  ["pink", "Pink"],
  ["brick", "Brick"],
  ["gold", "Gold"],
  ["grey", "Grey"],
];
const DATES: DateFormat[] = ["iso", "dots", "slashes", "us", "words"];

export function AppearancePage() {
  const p = prefs();
  const a = p.appearance;
  const usual = DEFAULTS.appearance;
  const look = (patch: Partial<Appearance>) => void attempt(() => setAppearance(patch));
  const day = new Date();
  // on the 5th of May nobody could tell the day from the month
  const example = new Date(day.getFullYear(), 11, 31, 17, 5);
  return (
    <>
      <Card
        title="Colours"
        resets={() => {
          setTheme("system");
          look({ accent: usual.accent });
        }}
      >
        <Rows label="Theme" hint="“System” follows your device.">
          <Seg
            label="Theme"
            value={theme.value}
            options={[
              ["system", "System"],
              ["light", "Light"],
              ["dark", "Dark"],
            ]}
            onChange={setTheme}
          />
        </Rows>
        <Rows label="Accent colour" hint="Of buttons, links and what is selected.">
          <span class="swatches" role="group" aria-label="Accent colour">
            {ACCENTS.map(([k, l]) => (
              <button
                key={k}
                type="button"
                data-accent={k}
                aria-pressed={a.accent === k}
                aria-label={l}
                title={l}
                onClick={() => look({ accent: k })}
              />
            ))}
          </span>
        </Rows>
      </Card>
      <Card title="Layout" resets={() => look({ ...usual, accent: a.accent, menu: a.menu })}>
        <Rows label="Text size">
          <Seg
            label="Text size"
            value={a.size}
            options={[
              ["small", "Small"],
              ["normal", "Normal"],
              ["large", "Large"],
              ["larger", "Larger"],
            ]}
            onChange={(size) => look({ size })}
          />
        </Rows>
        <Rows label="Spacing" hint="“Compact” fits more on the screen.">
          <Seg
            label="Spacing"
            value={a.density}
            options={[
              ["normal", "Comfortable"],
              ["compact", "Compact"],
            ]}
            onChange={(density) => look({ density })}
          />
        </Rows>
        <Rows label="Corners">
          <Seg
            label="Corners"
            value={a.corners}
            options={[
              ["square", "Square"],
              ["normal", "Normal"],
              ["round", "Round"],
            ]}
            onChange={(corners) => look({ corners })}
          />
        </Rows>
        <Rows label="Page width" hint="Makes a difference on wide screens only.">
          <Seg
            label="Page width"
            value={a.width}
            options={[
              ["normal", "Limited"],
              ["full", "Whole window"],
            ]}
            onChange={(width) => look({ width })}
          />
        </Rows>
      </Card>
      <Card title="Date and time" resets={["dateFormat", "timeFormat"]}>
        <Pick
          label="Dates"
          value={p.dateFormat}
          options={[
            ["auto", `As this browser does (${formatDay(example, "auto")})`],
            ...DATES.map((d): [DateFormat, string] => [d, formatDay(example, d)]),
          ]}
          onChange={(dateFormat) => set({ dateFormat })}
        />
        <Pick
          label="Times"
          value={p.timeFormat}
          options={[
            ["auto", `As this browser does (${formatTime(example, "auto")})`],
            ...(["24", "12"] as const).map((t): [TimeFormat, string] => [t, formatTime(example, t)]),
          ]}
          onChange={(timeFormat) => set({ timeFormat })}
        />
      </Card>
      <Card title="Keyboard" resets={["keys"]}>
        <Switch
          label="Single letters as shortcuts"
          hint="For example N for the next page, or ? for the list of all shortcuts. Never while you type in a field."
          on={p.keys}
          onChange={(keys) => set({ keys })}
        />
      </Card>
    </>
  );
}

export function MenuPage() {
  const p = prefs();
  const all = groups();
  const order = (keys: string[]) => {
    // the other groups stay as they are
    const rest = all.flatMap((g) => g.entries.map((e) => e.key)).filter((k) => !keys.includes(k));
    return [...rest, ...keys];
  };
  return (
    <>
      <Card title="Start page" resets={["start"]}>
        <Pick
          label="First page after opening whitepaper"
          hint="The name at the top of the menu leads there as well."
          value={p.start}
          options={[
            ...all.flatMap((g) => g.entries).map((e): [string, string] => [e.key, e.label]),
            ...savedViews.value.map((v): [string, string] => [`view:${v.id}`, `View: ${v.name}`]),
          ]}
          onChange={(start) => set({ start })}
        />
      </Card>
      <Card title="Menu">
        <Rows label="Style" hint="Also with the button at the bottom of the menu.">
          <Seg
            label="Style"
            value={p.appearance.menu}
            options={[
              ["full", "Icons and names"],
              ["icons", "Icons only"],
            ]}
            onChange={(menu) => void attempt(() => setAppearance({ menu }))}
          />
        </Rows>
        <Switch
          label="Show what is waiting"
          hint="The number of documents in the inbox and of failed tasks."
          on={p.menuCounts}
          onChange={(menuCounts) => set({ menuCounts })}
        />
      </Card>
      <Card
        title="Entries"
        resets={["menuOrder", "hiddenMenu"]}
        hint={`Untick what you do not need, and put the rest in order. “${SETTINGS.label}” always stays.`}
      >
        <div class="columns">
          {all.map((g) => (
            <div key={g.title}>
              <h3>{g.title || "Top"}</h3>
              <Arrange
                label={g.title || "Top"}
                items={g.entries.map(({ key, label }) => ({ key, label }))}
                hidden={p.hiddenMenu}
                onChange={(keys, hiddenMenu) => set({ menuOrder: order(keys), hiddenMenu })}
              />
            </div>
          ))}
        </div>
      </Card>
      <Card title="Saved views in the menu" resets={["viewOrder", "hiddenViews"]}>
        {savedViews.value.length ? (
          <Arrange
            label="Saved views in the menu"
            items={orderedViews().map((v) => ({ key: v.id, label: v.name }))}
            hidden={p.hiddenViews}
            onChange={(viewOrder, hiddenViews) => set({ viewOrder, hiddenViews })}
          />
        ) : (
          <NoViews />
        )}
      </Card>
    </>
  );
}

const NoViews = () => (
  <p class="muted">
    There are no saved views yet. Filter the <Link href="/documents">documents</Link> and choose “Save view”.
  </p>
);

export function DashboardPage() {
  const p = prefs();
  const labels = new Map(SECTIONS);
  const sections = arrange(
    SECTIONS.map(([k]) => k),
    p.sectionOrder,
  );
  const views = arrange(
    savedViews.value.map((v) => v.id),
    dashboardViews(),
  );
  return (
    <>
      <Card title="Parts of the dashboard" resets={["sectionOrder", "hiddenSections"]}>
        <Arrange<Section>
          label="Parts of the dashboard"
          items={sections.map((key) => ({ key, label: labels.get(key)! }))}
          hidden={p.hiddenSections}
          onChange={(sectionOrder, hiddenSections) => set({ sectionOrder, hiddenSections })}
        />
      </Card>
      <Card title="Saved views on the dashboard" hint="Each shows its first documents.">
        {views.length ? (
          <Arrange
            label="Saved views on the dashboard"
            items={views.map((id) => ({ key: id, label: savedViews.value.find((v) => v.id === id)!.name }))}
            hidden={views.filter((id) => !dashboardViews().includes(id))}
            onChange={(order, hidden) =>
              void attempt(() => setDashboardViews(order.filter((id) => !hidden.includes(id))))
            }
          />
        ) : (
          <NoViews />
        )}
      </Card>
      <Card title="How much" resets={["cards", "deadlineDays"]}>
        <Pick
          label="Documents in each part"
          value={p.cards}
          options={[4, 8, 12, 16, 24].map((n): [number, string] => [n, String(n)])}
          onChange={(cards) => set({ cards })}
        />
        <Pick
          label="Show missed deadlines for"
          value={p.deadlineDays}
          options={[
            [0, "Not at all"],
            [14, "2 weeks"],
            [30, "A month"],
            [90, "3 months"],
            [365, "A year"],
          ]}
          onChange={(deadlineDays) => set({ deadlineDays })}
        />
      </Card>
    </>
  );
}

const ORDERS: [string, string][] = [
  ["", "Created, newest first"],
  ["created", "Created, oldest first"],
  ["-added", "Added, newest first"],
  ["-modified", "Changed, newest first"],
  ["title", "Title, A to Z"],
  ["correspondent__name", "Correspondent, A to Z"],
  ["archive_serial_number", "Serial number"],
];

export function ListPage() {
  const p = prefs();
  const shown = columnsOf(p);
  const labels = new Map<Column, string>([
    ...COLUMNS.map(([k, l]): [Column, string] => [k, l]),
    ...customFields.value.map((f): [Column, string] => [`cf:${f.id}`, `${f.name} (custom field)`]),
  ]);
  // the shown ones in their order, below them what could be added
  const keys = [...shown.filter((k) => labels.has(k)), ...[...labels.keys()].filter((k) => !shown.includes(k))];
  return (
    <>
      <Card title="Documents" resets={["listView", "thumbs", "pageSize", "ordering"]}>
        <Rows label="Show as">
          <Seg
            label="Show as"
            value={p.listView}
            options={[
              [
                "table",
                <>
                  <Icon name="list" /> Table
                </>,
              ],
              [
                "cards",
                <>
                  <Icon name="grid" /> Cards
                </>,
              ],
            ]}
            onChange={(listView) => set({ listView })}
          />
        </Rows>
        <Rows label="Size of the previews">
          <Seg
            label="Size of the previews"
            value={p.thumbs}
            options={[
              ["small", "Small"],
              ["medium", "Medium"],
              ["large", "Large"],
            ]}
            onChange={(thumbs) => set({ thumbs })}
          />
        </Rows>
        <Pick
          label="Documents on a page"
          value={p.pageSize}
          options={PAGE_SIZES.map((n): [number, string] => [n, String(n)])}
          onChange={(pageSize) => set({ pageSize })}
        />
        <Pick
          label="Order"
          hint="A search lists the best matches first."
          value={p.ordering}
          options={ORDERS}
          onChange={(ordering) => set({ ordering })}
        />
      </Card>
      <Card
        title="Columns"
        resets={["columns", "hiddenColumns"]}
        hint="From left to right in the table. The cards show the same."
      >
        <Arrange<Column>
          label="Columns"
          items={keys.map((key) => ({ key, label: labels.get(key)!, fixed: key === "title" }))}
          hidden={keys.filter((k) => !shown.includes(k))}
          // a column whose field is not known here (yet) is not lost
          onChange={(order, hidden) =>
            set({ columns: [...order.filter((k) => !hidden.includes(k)), ...shown.filter((k) => !labels.has(k))] })
          }
        />
      </Card>
      <Card title="Labels" resets={["byUse"]}>
        <Pick
          label="Order of tags, correspondents and types"
          hint="Wherever one is chosen from a list."
          value={p.byUse ? "use" : "name"}
          options={[
            ["name", "By name"],
            ["use", "Most used first"],
          ]}
          onChange={(v) => set({ byUse: v === "use" })}
        />
      </Card>
    </>
  );
}

const PANELS: [Panel, string][] = [
  ["notes", "Notes"],
  ["tools", "File tools"],
  ["similar", "Similar documents"],
  ["content", "Content"],
];

export function DocumentPage() {
  const p = prefs();
  return (
    <>
      <Card title="Layout" resets={["previewSide", "openPanels", "tagPicker"]}>
        <Rows label="Preview" hint="Without it, “Open” shows the file in a tab of its own.">
          <Seg
            label="Preview"
            value={p.previewSide}
            options={[
              ["left", "Left"],
              ["right", "Right"],
              ["off", "Off"],
            ]}
            onChange={(previewSide) => set({ previewSide })}
          />
        </Rows>
        <Pick
          label="Choosing tags"
          hint="Of more than 40 tags the most used are shown, and a field finds the others."
          value={p.tagPicker}
          options={[
            ["all", "All of them to click on"],
            ["list", "The chosen ones, and a list"],
          ]}
          onChange={(tagPicker) => set({ tagPicker })}
        />
        {PANELS.map(([k, l]) => (
          <Switch
            key={k}
            label={`“${l}” is open from the start`}
            on={p.openPanels.includes(k)}
            onChange={(on) => set({ openPanels: on ? [...p.openPanels, k] : p.openPanels.filter((x) => x !== k) })}
          />
        ))}
      </Card>
      <Card title="Saving and deleting" resets={["afterSave", "askTrash"]}>
        <Pick
          label="After “Save”"
          value={p.afterSave}
          options={[
            ["stay", "Stay on the document"],
            ["next", "Go to the next one of the list"],
          ]}
          onChange={(afterSave) => set({ afterSave })}
        />
        <Switch
          label="Ask before a document goes to the trash"
          hint="It can be taken out of the trash again either way."
          on={p.askTrash}
          onChange={(askTrash) => set({ askTrash })}
        />
      </Card>
    </>
  );
}
