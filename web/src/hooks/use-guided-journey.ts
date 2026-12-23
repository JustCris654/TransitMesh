import { useCallback, useEffect, useState, type ComponentType } from 'react'
import type { GuidanceProps } from '../components/guidance/guidance.tsx'
import { unlockSound } from '../device/signals.ts'
import { deleteJourney, loadJourney, saveJourney, type GuidedJourney } from '../lib/guided-journey.ts'

/** The code of the guidance comes when it is needed: most visits only look for a journey. */
async function loadScreen(): Promise<ComponentType<GuidanceProps>> {
  return (await import('../components/guidance/guidance.tsx')).Guidance
}

/** The journey under guidance with its screen; at the start the one that was under way when the page was closed. */
export function useGuidedJourney() {
  const [guided, setGuided] = useState<{ journey: GuidedJourney; Screen: ComponentType<GuidanceProps> } | null>(null)
  /** The guidance could not start, or broke: `journey` is what a page loaded again can go on with. */
  const [failure, setFailure] = useState<{ journey: GuidedJourney | null } | null>(null)

  const open = useCallback((journey: GuidedJourney) => {
    loadScreen().then(
      (Screen) => setGuided({ journey, Screen }),
      (error) => {
        console.error('Guidance not loaded', error)
        setFailure({ journey })
      },
    )
  }, [])
  const start = useCallback(
    (journey: GuidedJourney) => {
      unlockSound()
      setFailure(null)
      open(journey)
    },
    [open],
  )
  const end = useCallback(() => setGuided(null), [])
  const giveUp = useCallback(() => {
    deleteJourney()
    setGuided(null)
    setFailure({ journey: null })
  }, [])
  /** A page that is open while a new version is published asks for code that is no longer there. */
  const reload = useCallback(() => {
    if (failure?.journey) saveJourney(failure.journey)
    location.reload()
  }, [failure])

  useEffect(() => {
    const journey = loadJourney()
    if (journey) open(journey)
  }, [open])

  return { guided, hasFailed: failure !== null, start, end, giveUp, reload }
}
