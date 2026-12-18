import { useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { createRootRoute, createRoute, createRouter, Link, RouterProvider } from '@tanstack/react-router'
import { Article } from './article'
import { guides, type Guide } from './guides'
import { Header, Outline, Pagination, Sidebar } from './navigation'
import './style.css'

function Page({ guide }: { guide: Guide }) {
  useEffect(() => {
    document.title = guide.title + ' · Lil Code Docs'
  }, [guide])
  return (
    <>
      <a className="skip" href="#main">Skip to content</a>
      <Header guide={guide} />
      <div className="layout">
        <Sidebar />
        <main id="main" tabIndex={-1}>
          <Article guide={guide} />
          <Pagination guide={guide} />
        </main>
        <Outline guide={guide} />
      </div>
    </>
  )
}

const rootRoute = createRootRoute({
  notFoundComponent: () => (
    <main className="not-found"><h1>Page not found</h1><Link to="/">Back to Lil Code Docs</Link></main>
  ),
})

const pages = guides.map(guide => createRoute({
  getParentRoute: () => rootRoute,
  path: guide.path,
  component: () => <Page guide={guide} />,
}))

const router = createRouter({ routeTree: rootRoute.addChildren(pages), scrollRestoration: true })
createRoot(document.getElementById('root')!).render(<RouterProvider router={router} />)
