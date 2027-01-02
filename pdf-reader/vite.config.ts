import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  base: '/reader/',
  plugins: [react(), tailwindcss()],
  build: {
    outDir: '../vendor/pdfjs/reader',
    emptyOutDir: true,
    target: 'es2022',
    assetsInlineLimit: 8192,
    rollupOptions: {
      external: ['/build/pdf.mjs'],
      output: {
        entryFileNames: 'assets/[name].js',
        chunkFileNames: 'assets/[name]-[hash].js',
        assetFileNames: 'assets/[name][extname]',
      },
    },
  },
});
