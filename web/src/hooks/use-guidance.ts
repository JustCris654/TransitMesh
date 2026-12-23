import { useEffect, useRef, useState } from 'react'
import { startSession, type Session, type SessionEvent, type SessionView } from '../guidance/session.ts'
import type { GuidedJourney } from '../lib/guided-journey.ts'

/** Runs the guidance of a journey while the component is on the screen. */
export function useGuidance(journey: GuidedJourney) {
  const [view, setView] = useState<SessionView | null>(null)
  const sessionRef = useRef<Session | null>(null)

  useEffect(() => {
    const session = startSession({ journey, onChange: setView })
    sessionRef.current = session
    return () => {
      sessionRef.current = null
      session.stop()
    }
  }, [journey])

  return {
    view,
    send: (event: SessionEvent) => sessionRef.current?.send(event),
    setRecording: (isWanted: boolean) => sessionRef.current?.setRecording(isWanted),
  }
}
