import {
  getDashboardSnapshot,
  onModulesChanged,
  popoutModule,
  removeBookmark,
  removeRecentFile,
  saveSettings,
  switchModule,
  toggleCalculatorPopup,
  upsertBookmark,
  upsertRecentFile,
} from "../api";
import {
  DEFAULT_SETTINGS,
  type AppSettings,
  type Bookmark,
  type FileKind,
  type ModuleId,
  type ModuleUsage,
  type RecentFile,
} from "../types";

const VALID_MODULES: ReadonlySet<string> = new Set([
  "dashboard",
  "browser",
  "note_work",
  "chess",
]);

function readInitialWindowParams(): {
  module: ModuleId;
  isPopout: boolean;
  popupMode: "calc" | null;
} {
  const params = new URLSearchParams(window.location.search);
  const rawModule = params.get("module") ?? "dashboard";
  const module = VALID_MODULES.has(rawModule) ? (rawModule as ModuleId) : "dashboard";
  const isPopout = params.get("popout") === "1";
  const popupMode = params.get("popup") === "calc" ? "calc" : null;
  return { module, isPopout, popupMode };
}

class ShellStore {
  activeModule = $state<ModuleId>("dashboard");
  isPopout = $state<boolean>(false);
  popupMode = $state<"calc" | null>(null);
  recentFiles = $state<RecentFile[]>([]);
  bookmarks = $state<Bookmark[]>([]);
  settings = $state<AppSettings>({ ...DEFAULT_SETTINGS });
  activeModules = $state<ModuleUsage[]>([]);
  pendingBrowserUrl = $state<string | null>(null);
  pendingNoteOpenPath = $state<string | null>(null);
  pendingWorkOpenPath = $state<string | null>(null);
  pendingNoteWorkTab = $state<"note" | "work" | null>(null);
  errorMessage = $state<string | null>(null);
  ready = $state<boolean>(false);

  private unlistenModules: (() => void) | null = null;
  private disposed = false;

  constructor() {
    const initial = readInitialWindowParams();
    this.activeModule = initial.module;
    this.isPopout = initial.isPopout;
    this.popupMode = initial.popupMode;
  }

  private async runSafely(task: () => Promise<void>): Promise<boolean> {
    try {
      this.errorMessage = null;
      await task();
      return true;
    } catch (err) {
      this.errorMessage = String(err);
      return false;
    }
  }

  async init(): Promise<void> {
    this.disposed = false;
    await this.runSafely(async () => {
      const snapshot = await getDashboardSnapshot();
      if (this.disposed) return;
      this.recentFiles = snapshot.recent_files;
      this.bookmarks = snapshot.bookmarks;
      this.settings = snapshot.settings;
      this.activeModules = snapshot.active_modules;
      const off = await onModulesChanged((usage) => {
        if (!this.disposed) {
          this.activeModules = usage;
        }
      });
      if (this.disposed) {
        off();
        return;
      }
      this.unlistenModules?.();
      this.unlistenModules = off;
      this.ready = true;
    });
  }

  dispose(): void {
    this.disposed = true;
    this.unlistenModules?.();
    this.unlistenModules = null;
  }

  async openModule(module: ModuleId): Promise<void> {
    if (this.activeModule === module) return;
    await this.runSafely(async () => {
      this.activeModules = await switchModule(module);
      this.activeModule = module;
    });
  }

  async openBookmarkInBrowser(url: string): Promise<void> {
    this.pendingBrowserUrl = url;
    await this.openModule("browser");
  }

  async openSearchInBrowser(query: string): Promise<void> {
    const clean = query.trim();
    if (clean) {
      this.pendingBrowserUrl = clean;
    }
    await this.openModule("browser");
  }

  async openFileInNoteWork(path: string): Promise<void> {
    this.pendingNoteOpenPath = path;
    this.pendingNoteWorkTab = "note";
    await this.openModule("note_work");
  }

  async openWorkFileInNoteWork(path: string): Promise<void> {
    this.pendingWorkOpenPath = path;
    this.pendingNoteWorkTab = "work";
    await this.openModule("note_work");
  }

  async popoutCurrent(): Promise<void> {
    if (this.activeModule === "dashboard" || this.isPopout) return;
    await this.runSafely(async () => {
      await popoutModule(this.activeModule);
      this.activeModule = "dashboard";
    });
  }

  async toggleCalculator(): Promise<void> {
    await this.runSafely(async () => {
      await toggleCalculatorPopup();
    });
  }

  async addBookmark(url: string, title: string, folder: string): Promise<boolean> {
    const cleanUrl = url.trim();
    if (!cleanUrl || /^(about|javascript|data):/i.test(cleanUrl)) return false;
    const normalizedUrl = /^https?:\/\//i.test(cleanUrl) ? cleanUrl : `https://${cleanUrl}`;
    const cleanTitle = title.trim() || normalizedUrl;
    return this.runSafely(async () => {
      const saved = await upsertBookmark(normalizedUrl, cleanTitle, folder.trim());
      this.bookmarks = [saved, ...this.bookmarks.filter((b) => b.id !== saved.id)];
    });
  }

  async deleteBookmark(id: number): Promise<void> {
    await this.runSafely(async () => {
      await removeBookmark(id);
      this.bookmarks = this.bookmarks.filter((b) => b.id !== id);
    });
  }

  async recordRecentFile(path: string, title: string, kind: FileKind): Promise<boolean> {
    const cleanPath = path.trim();
    if (!cleanPath) return false;
    return this.runSafely(async () => {
      const saved = await upsertRecentFile(cleanPath, title.trim() || cleanPath, kind);
      this.recentFiles = [saved, ...this.recentFiles.filter((f) => f.id !== saved.id)];
    });
  }

  async deleteRecentFile(id: number): Promise<void> {
    await this.runSafely(async () => {
      await removeRecentFile(id);
      this.recentFiles = this.recentFiles.filter((f) => f.id !== id);
    });
  }

  async updateSettings(next: AppSettings): Promise<void> {
    const payload = { ...next };
    await this.runSafely(async () => {
      await saveSettings(payload);
      this.settings = payload;
    });
  }
}

export const shell = new ShellStore();
