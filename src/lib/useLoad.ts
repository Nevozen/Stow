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
        setData(value)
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
