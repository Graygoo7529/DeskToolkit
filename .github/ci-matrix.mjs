import { spawnSync } from 'node:child_process'

const projects = ['DeskTodo', 'DeskPilot', 'DeskAuth', '2FAuth', 'APIConfig', 'DeskFinger']
const uiConsumers = ['DeskTodo', 'DeskAuth', 'APIConfig']

function changedFiles() {
  const base = process.env.BASE_SHA
  if (!base || /^0+$/.test(base) || process.env.GITHUB_REF_TYPE === 'tag') return null

  // HEAD is the tested merge commit on PRs. A move must check both old and new paths.
  const diff = spawnSync('git', ['diff', '--name-only', '--no-renames', '-z', base, 'HEAD'], { encoding: 'utf8' })
  if (diff.status !== 0) {
    console.error('Cannot compare with the base commit; running all checks.')
    return null
  }
  return diff.stdout.split('\0').filter(Boolean)
}

function plan(files) {
  // paths-ignore skips docs-only runs. Exclude those files in mixed commits as well.
  const paths = files?.filter(path => !/\.md$|^(docs|assets|README[^/]*\.assets)\/|^LICENSE$|\/OFL[^/]*\.txt$/.test(path))
  if (!paths || paths.some(path => !projects.includes(path.split('/')[0]) && !path.startsWith('ui/'))) {
    return projects.map(project => ({ project, rust: true }))
  }

  const shared = paths.some(path => path.startsWith('ui/'))
  return projects.flatMap(project => {
    const local = paths.filter(path => path.startsWith(`${project}/`))
    if (!local.length && !(shared && uiConsumers.includes(project))) return []
    const rust = local.some(path => path.startsWith(`${project}/src-tauri/`) || path.startsWith('APIConfig/definitions/'))
    return [{ project, rust }]
  })
}

console.log(`projects=${JSON.stringify(plan(changedFiles()))}`)
