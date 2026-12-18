import { useEffect, useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { createRootRoute, createRoute, createRouter, Link, RouterProvider, useLocation } from '@tanstack/react-router'
import { Article } from './article'
import { guides, type Guide } from './guides'
import { Header, Outline, Pagination, Sidebar } from './navigation'
import { filterReference } from './search'
import './style.css'

function Page({ guide }: { guide: Guide }) {
  const [query, setQuery] = useState('')
  const hash = useLocation({ select: location => location.hash })
  const visible = useMemo(() => filterReference(guide, query), [guide, query])
  useEffect(() => {
    // A method selected via global search can be outside the current filter.
    if (hash && document.getElementById(hash) === null) setQuery('')
  }, [hash])
  useEffect(() => {
    document.title = guide.title + ' · Lil Code Docs'
  }, [guide])
  return (
    <>
      <a className="skip" href="#main">Skip to content</a>
      <Header guide={visible} />
      <div className="layout">
        <Sidebar />
        <main id="main" tabIndex={-1}>
          <Article guide={visible} query={query} setQuery={setQuery} hash={hash} />
          <Pagination guide={guide} />
        </main>
        <Outline guide={visible} />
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
