# Examples

Try one change in a temporary directory and check the result before you change your project. These examples use [Struo](/guide/getting-started#installation) and a shell on macOS or Linux. You don't need an account or a remote worker.

## Build caching

- [Restore a cached file](/examples/restore-a-file). Delete an output and check that Struo can bring it back without running the script again.
- [Trace a script dependency](/examples/script-dependency). Change the input to one script and see why the next script can still reuse its result.

## Testing

- [Preview affected tests](/examples/affected-tests). Compare a change to one component with a change to a shared file, without running tests.

## Find an example for your project

For a complete starter, look up your [target kind](/reference/prelude/) and run the `struo query example` command on its page. For instance, to print the files for a Node.js test without writing them into your project:

```sh
struo query example node_test node-test-minimal
```

An agent can fetch the same files with [struo_query_example](/reference/mcp/tools#struo_query_example). To run this starter, save `greeting.test.mjs` and `struo.star` in a new directory and run `struo test tests` there with [Node.js 24 or later](/reference/prelude/node_test). Expect one passing test.
