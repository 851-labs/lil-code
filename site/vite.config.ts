import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { clientSource } from './src/examples.ts'

// Build the downloadable reader from the exact snippets shown in the guide.
const reader = 'examples/watch.py'

export default defineConfig({
  plugins: [
    react(),
    {
      name: 'python-reader',
      configureServer(server) {
        server.middlewares.use('/' + reader, (_request, response) => {
          response.setHeader('Content-Type', 'text/plain; charset=utf-8')
          response.setHeader('Content-Disposition', 'attachment')
          response.end(clientSource)
        })
      },
      generateBundle() {
        this.emitFile({ type: 'asset', fileName: reader, source: clientSource })
      },
    },
  ],
})
