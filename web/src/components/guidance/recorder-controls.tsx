import { useEffect, useState } from 'react'
import { countEvents, deleteRecording, exportRecording, isRecordingWanted, setRecordingWanted } from '../../guidance/recorder.ts'

/** The tester records the track of the journey, exports it or deletes it. Without `onChange` there is no journey to record. */
export function RecorderControls({ onChange }: { onChange?: (isWanted: boolean) => void }) {
  const [isWanted, setIsWanted] = useState(isRecordingWanted)
  const [count, setCount] = useState(0)

  useEffect(() => {
    let isGone = false
    void countEvents().then((events) => !isGone && setCount(events), () => {})
    return () => {
      isGone = true
    }
  }, [])

  function handleChange(wanted: boolean) {
    setIsWanted(wanted)
    setRecordingWanted(wanted)
    onChange?.(wanted)
  }

  async function handleDelete() {
    await deleteRecording()
    setCount(0)
    // What is recorded from here on needs its own start.
    if (isWanted) onChange?.(true)
  }

  if (!onChange && count === 0) return null
  return (
    <div className="guidance__recorder">
      {onChange && (
        <label>
          <input type="checkbox" checked={isWanted} onChange={(event) => handleChange(event.target.checked)} /> Registra il percorso per i test
        </label>
      )}
      <p className="guidance__note">La traccia contiene le tue posizioni e resta su questo telefono: solo tu puoi esportarla o eliminarla.</p>
      {count > 0 && (
        <div className="guidance__taps">
          <button type="button" className="button button--chip" onClick={() => void exportRecording()}>
            Esporta la traccia
          </button>
          <button type="button" className="button button--chip" onClick={() => void handleDelete()}>
            Elimina la traccia
          </button>
        </div>
      )}
    </div>
  )
}
