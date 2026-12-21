const TABS = ["trace", "dialogs", "controller", "clicklog", "uimap", "system", "requester", "photo"];
const TAB_SUBTITLES = {
  trace: "Outbound requests and finished responses · pick an endpoint to see the raw data.",
  requester: "Decode responses, pack requests and send them through the game's own functions.",
  dialogs: "Component tree of each dialog the game opens, as JSON.",
  controller: "Current screen, loading, popups and the game's interactive areas.",
  clicklog: "Records the path, class and effect of every button you press in the game; copy to share.",
  uimap: "Map of the screens seen so far: redraws each one, numbers every pressable path and where each button leads.",
  system: "RAM, GC heap, CPU, threads and DLLs of the game process.",
  photo: "Feeds a picture from this PC into the game's photo saving: the game names it, hashes it and registers it like its own screenshot.",
};
const selectTab = (name, focus) => {
  if (!TABS.includes(name)) name = "trace";
  for (const tabName of TABS) {
    const selected = tabName === name;
    const tab = document.getElementById(`tab-${tabName}`);
    tab.setAttribute("aria-selected", String(selected));
    tab.tabIndex = selected ? 0 : -1;
    document.getElementById(`panel-${tabName}`).hidden = !selected;
    if (selected && focus) tab.focus();
  }
  const subtitle = document.getElementById("tab-subtitle");
  if (subtitle) subtitle.textContent = TAB_SUBTITLES[name];
  if (name === "dialogs" && !document.body.classList.contains("locked")) refreshDialogTrace();
  if (name === "clicklog" && !document.body.classList.contains("locked")) refreshClickLog();
  if (name === "uimap" && !document.body.classList.contains("locked")) refreshUiMap();
  try {
    window.localStorage.setItem("agnes-tab", name);
  } catch (error) {
  }
  try {
    if (window.location.hash !== `#${name}`) window.history.replaceState(null, "", `#${name}`);
  } catch (error) {
  }
};
for (const tabName of TABS) {
  const tab = document.getElementById(`tab-${tabName}`);
  tab.addEventListener("click", () => selectTab(tabName));
  tab.addEventListener("keydown", (event) => {
    const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    event.preventDefault();
    selectTab(TABS[(TABS.indexOf(tabName) + step + TABS.length) % TABS.length], true);
  });
}
const initialTab = () => {
  const fromHash = window.location.hash.replace("#", "");
  if (TABS.includes(fromHash)) return fromHash;
  try {
    const saved = window.localStorage.getItem("agnes-tab");
    if (TABS.includes(saved)) return saved;
  } catch (error) {
  }
  return "trace";
};
