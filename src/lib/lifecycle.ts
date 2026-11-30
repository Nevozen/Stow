import { invoke } from '@tauri-apps/api/core'

export interface UiIntents {
  closeRequested: boolean
  checkUpdates: boolean
}

export const lifecycle = {
  takeIntents: () => invoke<UiIntents>('take_ui_intents'),
}
