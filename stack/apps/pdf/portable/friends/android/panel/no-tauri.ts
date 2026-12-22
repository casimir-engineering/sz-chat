// The panel imports Tauri's dialog plugin only inside Tauri, which an Android app is not: this stands in for it.
export const open = async (): Promise<null> => null;
