import js from '@eslint/js'
import { defineConfig, globalIgnores } from 'eslint/config'
import reactHooks from 'eslint-plugin-react-hooks'
import tseslint from 'typescript-eslint'

export default defineConfig([
  globalIgnores(['dist', 'src-tauri', 'test-results']),
  js.configs.recommended,
  tseslint.configs.recommended,
  {
    files: ['browser-extension/**/*.js'],
    languageOptions: {
      globals: { chrome: 'readonly', document: 'readonly', navigator: 'readonly', URL: 'readonly' },
    },
  },
  {
    files: ['tests/**/*.mjs'],
    languageOptions: {
      globals: { AbortSignal: 'readonly', WebSocket: 'readonly', navigator: 'readonly' },
    },
  },
  {
    files: ['src/**/*.tsx'],
    plugins: { 'react-hooks': reactHooks },
    rules: reactHooks.configs.recommended.rules,
  },
])
