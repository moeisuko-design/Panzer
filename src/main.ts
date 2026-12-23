import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauriRuntime } from "./lib/api";
import "./app.css";
import App from "./App.svelte";

const target = document.getElementById("app");
if (!target) {
  throw new Error("Missing #app mount root");
}

try {
  mount(App, { target });
} finally {
  if (isTauriRuntime()) {
    void getCurrentWindow().show().catch(() => {});
  }
}
