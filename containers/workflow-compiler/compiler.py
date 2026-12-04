"""Lower the WorkflowBuilder v1 Python subset to an untrusted graph candidate."""

import ast
import hashlib
import json
import re
import sys

MAX_SOURCE = 65536
MAX_NODES = 128
FIELDS = {
    "activity": {"capability", "inputs"},
    "agent": {"role", "operation", "inputs"},
    "approval": {"kind", "subject"},
    "complete": {"outputs"},
    "review_loop": {"reviewer_role", "remediation_role", "subject", "max_attempts"},
    "repair_loop": {"validation_recipe", "repair_role", "subject", "max_attempts"},
    "task_group": {"task_source", "agent_role", "max_parallel"},
}


class Invalid(ValueError):
    pass


def require(ok, message):
    if not ok:
        raise Invalid(message)


def identifier(value):
    require(isinstance(value, str) and re.fullmatch("[a-z][a-z0-9_]{0,63}", value),
            "invalid identifier")
    return value


def keywords(call, allowed):
    require(not call.args, "keyword arguments required")
    result = {}
    for arg in call.keywords:
        require(arg.arg in allowed and arg.arg not in result, "unexpected keyword")
        result[arg.arg] = arg.value
    return result


def string(node):
    require(isinstance(node, ast.Constant) and type(node.value) is str, "expected string")
    return node.value


class Compiler:
    def __init__(self, source, file):
        self.file = file
        self.digest = hashlib.sha256(source.encode()).hexdigest()
        self.builder = None
        self.template = None
        self.built = False
        self.bindings = {}
        self.nodes = {}
        self.edges = []

    def value(self, node):
        if isinstance(node, ast.Dict):
            result = {}
            for key, value in zip(node.keys, node.values, strict=True):
                name = identifier(string(key))
                require(name not in result, "duplicate field")
                result[name] = self.value(value)
            return result
        if isinstance(node, ast.Constant) and type(node.value) in (str, int, bool):
            return node.value
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
            receiver = node.func.value
            require(isinstance(receiver, ast.Name) and len(node.args) == 1 and not node.keywords,
                    "invalid typed reference")
            name = identifier(string(node.args[0]))
            if receiver.id == self.builder and node.func.attr == "input":
                return {"workflow_input": name}
            if receiver.id in self.bindings and node.func.attr == "output":
                return {"node": self.bindings[receiver.id], "output": name}
        raise Invalid("unsupported input expression")

    def statement(self, stmt):
        require(not self.built, "statement after build")
        target = None
        if isinstance(stmt, ast.Assign):
            require(len(stmt.targets) == 1 and isinstance(stmt.targets[0], ast.Name),
                    "expected a single binding")
            target = identifier(stmt.targets[0].id)
            require(target not in self.bindings and target != self.builder, "reused binding")
        else:
            require(isinstance(stmt, ast.Expr), "unsupported statement")
        call = stmt.value
        require(isinstance(call, ast.Call), "expected DSL call")
        if self.builder is None:
            require(target and isinstance(call.func, ast.Name) and call.func.id == "WorkflowBuilder",
                    "expected builder declaration")
            args = keywords(call, {"schema_version", "name", "template"})
            require(set(args) == {"schema_version", "name", "template"}, "missing builder field")
            version = args["schema_version"]
            require(isinstance(version, ast.Constant) and type(version.value) is int
                    and version.value == 1, "unsupported schema version")
            self.name = identifier(string(args["name"]))
            self.template = string(args["template"])
            self.builder = target
            return
        fn = call.func
        require(isinstance(fn, ast.Attribute) and isinstance(fn.value, ast.Name)
                and fn.value.id == self.builder, "expected builder method")
        if fn.attr == "build":
            require(target == "workflow" and not call.args and not call.keywords, "invalid build")
            self.built = True
            return
        require(fn.attr in FIELDS and len(self.nodes) < MAX_NODES, "unsupported or excess node")
        args = keywords(call, FIELDS[fn.attr] | {"id", "depends_on", "display_name"})
        require("id" in args, "missing node id")
        uid = identifier(string(args.pop("id")))
        require(uid not in self.nodes, "duplicate node id")
        label = string(args.pop("display_name")) if "display_name" in args else uid.replace("_", " ")
        dependencies = args.pop("depends_on", None)
        if dependencies is not None:
            require(isinstance(dependencies, ast.List), "expected dependency list")
            seen = set()
            for item in dependencies.elts:
                require(isinstance(item, ast.Name) and item.id in self.bindings
                        and item.id not in seen, "unknown or duplicate dependency")
                seen.add(item.id)
                parent = self.bindings[item.id]
                edge_type = "dependency"
                if self.nodes[parent]["node_type"] == "approval":
                    edge_type = "approval"
                elif len(dependencies.elts) > 1:
                    edge_type = "join"
                self.edges.append({"from": parent, "to": uid, "edge_type": edge_type,
                                   "edge_id": f"{parent}.{uid}"})
        self.nodes[uid] = {
            "node_id": uid, "node_type": fn.attr, "display_name": label,
            "arguments": {key: self.value(expr) for key, expr in args.items()},
            "span": {"file": self.file, "source_digest": self.digest,
                     "start": {"line": call.lineno, "column": call.col_offset},
                     "end": {"line": call.end_lineno, "column": call.end_col_offset}},
        }
        if target is not None:
            self.bindings[target] = uid

    def compile(self, source):
        tree = ast.parse(source)
        require(tree.body and len(list(ast.walk(tree))) <= 8192, "empty or oversized syntax tree")
        imports = tree.body[0]
        require(isinstance(imports, ast.ImportFrom) and imports.level == 0
                and imports.module == "koolade_workflow" and len(imports.names) == 1
                and imports.names[0].name == "WorkflowBuilder" and not imports.names[0].asname,
                "expected DSL import")
        for stmt in tree.body[1:]:
            self.statement(stmt)
        require(self.built and self.nodes, "missing build or empty graph")
        return {"schema_version": 1, "name": self.name, "template": self.template,
                "source_digest": self.digest, "nodes": list(self.nodes.values()),
                "edges": self.edges}


def main():
    require(len(sys.argv) == 2 and sys.argv[1] in {"planning.py", "implementation.py"},
            "invalid phase source")
    data = sys.stdin.buffer.read(MAX_SOURCE + 1)
    require(len(data) <= MAX_SOURCE, "source exceeds size limit")
    source = data.decode("utf-8")
    graph = Compiler(source, sys.argv[1]).compile(source)
    print(json.dumps(graph, sort_keys=True, separators=(",", ":")))


if __name__ == "__main__":
    try:
        main()
    except (Invalid, SyntaxError, UnicodeError, RecursionError, ValueError) as error:
        # SyntaxError may contain source text; report only the location.
        message = str(error) if isinstance(error, Invalid) else type(error).__name__
        print(json.dumps({"stage": "source_validation", "message": message,
                          "line": getattr(error, "lineno", None)}), file=sys.stderr)
        sys.exit(1)
