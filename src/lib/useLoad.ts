import { useCallback, useEffect, useRef, useState } from 'react'
import { faultMessage } from './library.ts'

export function useLoad<T>(load: () => Promise<T>) {
  const [data, setData] = useState<T | null>(null)
  const [error, setError] = useState('')
  const request = useRef(0)
  const reload = useCallback(async () => {
    const current = ++request.current
    try {
      const value = await load()
      if (request.current === current) {
        // Polling mostly returns what we already have; keeping the old object
        // lets React skip the re-render.
        setData((previous) => previous !== null && JSON.stringify(previous) === JSON.stringify(value) ? previous : value)
        setError('')
      }
    } catch (problem) {
      if (request.current === current) setError(faultMessage(problem, 'Could not load the local library.'))
    }
  }, [load])
  useEffect(() => {
    void reload()
    return () => { request.current += 1 }
  }, [reload])
  return { data, error, reload, setData }
}
