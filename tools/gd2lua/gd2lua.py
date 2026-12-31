#!/usr/bin/env python3
"""Translates GDScript 2 to Lua 5.4 for the AfterDay Engine.

    gd2lua.py OUTPUT_FOLDER file.gd...

The result needs `godot.lua` (the table G), which holds Godot's value types, nodes and functions.
Arrays stay 0-based tables, dictionaries keep their order, vectors and colours are never changed
in place, and `await` runs on coroutines.
"""
import os
import re
import sys

LUA_WORDS = set("end local repeat then nil function goto until elseif do".split())
KEYWORDS = set("if elif else for while match break continue pass return class class_name extends is in as "
               "self signal func static const enum var await and or not true false null super".split())
TOKEN = re.compile(r"""
    (?P<ws>[ \t\r]+|\\\r?\n)|(?P<comment>\#[^\n]*)|(?P<nl>\n)
  | (?P<str>[&^r]?(?:\"\"\"(?:\\.|[^\\])*?\"\"\"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'))
  | (?P<num>0x[0-9a-fA-F_]+|0b[01_]+|(?:\d[\d_]*)?\.\d[\d_]*(?:[eE][-+]?\d+)?|\d[\d_]*\.?(?:[eE][-+]?\d+)?)
  | (?P<node>\$(?:"[^"]*"|[A-Za-z_][\w]*(?:/[\w.]+)*)|%(?=[A-Z])[A-Z]\w*(?![\w ]*%))
  | (?P<ann>@\w+)
  | (?P<id>[^\W\d]\w*)
  | (?P<op>\*\*=|<<=|>>=|\*\*|:=|->|==|!=|<=|>=|\+=|-=|\*=|/=|%=|&=|\|=|\^=|&&|\|\||<<|>>|\.\.|[-+*/%=<>!~&|^()\[\]{},.:;])
""", re.X | re.S)
VALUE_TYPES = {"Vector2", "Vector2i", "Vector3", "Vector3i", "Vector4", "Color", "Rect2", "Rect2i", "Basis",
               "Transform3D", "Transform2D", "Quaternion", "AABB", "Plane", "NodePath", "StringName", "RID"}
BUILTIN_FUNCTIONS = set("""abs absf absi sin cos tan asin acos atan atan2 sqrt pow exp log floor floorf floori ceil ceilf
ceili round roundf roundi min max minf maxf mini maxi clamp clampf clampi lerp lerpf lerp_angle inverse_lerp remap
smoothstep move_toward sign signf signi fmod fposmod posmod wrapf wrapi wrap deg_to_rad rad_to_deg randf randi
randf_range randi_range randomize seed str int float bool print prints printerr push_error push_warning range len
is_instance_valid is_zero_approx is_equal_approx is_nan snapped snappedf typeof load preload get_tree_ weakref hash
ease bezier_interpolate String Array Dictionary Callable type_string instance_from_id assert var_to_str
PackedStringArray PackedVector2Array PackedVector3Array PackedColorArray PackedFloat32Array PackedInt32Array
PackedByteArray db_to_linear linear_to_db rotate_toward angle_difference is_same""".split())
RESULT = {f: "float" for f in """absf sin cos tan asin acos atan atan2 sqrt exp log floorf ceilf roundf minf maxf clampf
lerpf lerp_angle inverse_lerp remap smoothstep move_toward signf fmod fposmod wrapf deg_to_rad rad_to_deg randf
randf_range float snappedf ease db_to_linear linear_to_db""".split()}
RESULT |= {f: "int" for f in "absi floori ceili roundi mini maxi clampi signi posmod wrapi randi randi_range int len typeof hash".split()}
RESULT |= {"str": "String", "String": "String", "bool": "bool", "is_instance_valid": "bool", "is_zero_approx": "bool",
           "is_equal_approx": "bool", "is_nan": "bool"}
# Methods of strings, arrays, dictionaries, vectors and callables: what they do depends on the value.
COMMON = set("""size is_empty has append push_back push_front pop_back pop_front insert remove_at erase clear keys values
get set duplicate sort sort_custom find rfind back front pick_random shuffle append_array slice map filter reduce any all merge
reverse resize fill max min count find_key get_or_add
length to_upper to_lower strip_edges begins_with ends_with split replace substr contains to_int to_float is_valid_int
is_valid_float is_valid_float_ capitalize left right pad_zeros lpad rpad join repeat uri_encode uri_decode trim_prefix trim_suffix format
get_slice get_slice_count hash unicode_at to_utf8_buffer get_string_from_utf8 md5_text get_extension get_file get_base_dir is_valid_filename validate_filename
get_basename path_join strip_escapes similarity to_ascii_buffer hex_encode
bsearch call callv call_deferred bind bindv is_valid is_null get_method get_object emit""".split())
BOOL_METHODS = set("""is_empty has begins_with ends_with contains is_valid is_valid_int is_valid_float has_method has_node
is_connected is_open has_meta has_focus is_visible_in_tree is_inside_tree any all is_queued_for_deletion""".split())


class Token:
    __slots__ = ("kind", "value", "line", "col", "first")

    def __init__(self, kind, value, line, col, first):
        self.kind, self.value, self.line, self.col, self.first = kind, value, line, col, first


def tokenize(text, name):
    tokens, at, line, start, first = [], 0, 1, 0, True
    while at < len(text):
        m = TOKEN.match(text, at)
        if not m:
            raise SyntaxError(f"{name}:{line}: {text[at:at + 20]!r}")
        kind, value = m.lastgroup, m.group()
        # `%Name` is a unique node only where a value may start; otherwise it is a remainder.
        if kind == "node" and value[0] == "%" and tokens and (
                tokens[-1].kind in ("str", "num", "id") and tokens[-1].value not in KEYWORDS or tokens[-1].value in (")", "]", "}")):
            m = re.compile("%").match(text, at)
            kind, value = "op", "%"
        if kind == "id" and value in KEYWORDS:
            kind = "kw"
        if kind == "nl":
            first = True
        elif kind not in ("ws", "comment"):
            col = len(text[start:at].expandtabs(4))
            tokens.append(Token(kind, value, line, col, first))
            first = False
        for i in range(value.count("\n")):
            line += 1
            start = text.rfind("\n", 0, m.end()) + 1
        at = m.end()
    tokens += [Token("end", "", line + 1, -1, True) for _ in range(8)]
    return tokens


class E:
    """An expression as Lua text, with what is known about its type."""
    __slots__ = ("lua", "type", "kind", "parts")

    def __init__(self, lua, type=None, kind=None, parts=None):
        self.lua, self.type, self.kind, self.parts = lua, type, kind, parts


class Class:
    def __init__(self, name, base):
        self.name, self.base = name, base
        self.scripts = {}
        self.vars, self.funcs, self.consts, self.statics, self.signals, self.inner = {}, {}, {}, {}, [], {}


BINARY = {"or": 1, "||": 1, "and": 2, "&&": 2, "in": 4, "==": 5, "!=": 5, "<": 5, ">": 5, "<=": 5, ">=": 5,
          "|": 6, "^": 7, "&": 8, "<<": 9, ">>": 9, "+": 10, "-": 10, "*": 11, "/": 11, "%": 11, "**": 13}


def safe(name):
    return name + "_" if name in LUA_WORDS else name


class Translator:
    def __init__(self, path, project):
        self.path = path
        self.project = project
        self.tokens = tokenize(open(path, encoding="utf-8").read(), path)
        self.at = 0
        self.depth = 0
        self.out = []
        self.level = 0
        self.scopes = []
        self.classes = []
        self.labels = 0
        self.static = False
        self.returns = None

    # --- tokens
    def peek(self, ahead=0):
        return self.tokens[min(self.at + ahead, len(self.tokens) - 1)]

    def next(self):
        token = self.tokens[self.at]
        self.at += 1
        return token

    def fail(self, what):
        t = self.peek()
        raise SyntaxError(f"{self.path}:{t.line}: {what}, found {t.value!r}")

    def ends(self):
        """Whether the statement is over before the next token."""
        t = self.peek()
        return t.kind == "end" or t.value == ";" or (t.first and self.depth == 0)

    def test(self, value):
        t = self.peek()
        return t.value == value and t.kind in ("op", "kw") and not (t.first and self.depth == 0)

    def accept(self, value):
        if self.test(value):
            return self.next()

    def expect(self, value):
        if not self.accept(value):
            self.fail(f"expected {value!r}")

    def name(self):
        t = self.next()
        if t.kind not in ("id", "kw"):
            self.at -= 1
            self.fail("expected a name")
        return t.value

    # --- output
    def emit(self, line):
        self.out.append("\t" * self.level + line if line else "")

    # --- names
    def declare(self, name, type=None):
        self.scopes[-1][name] = type

    def local(self, name):
        for scope in reversed(self.scopes):
            if name in scope:
                return scope
        return None

    def member(self, name):
        """(class, kind, type) of a name declared in the class around, or in a parent of the project."""
        cls = self.classes[-1]
        seen = 0
        while cls and seen < 9:
            if name in cls.vars:
                return cls, "var", cls.vars[name]
            if name in cls.statics:
                return cls, "static", cls.statics[name]
            if name in cls.consts:
                return cls, "const", cls.consts[name]
            if name in cls.funcs:
                return cls, "func", cls.funcs[name]
            if name in cls.signals:
                return cls, "signal", None
            if name in cls.inner:
                return cls, "class", None
            cls = self.project.get(cls.base)
            seen += 1
        if len(self.classes) > 1:
            outer = self.classes[0]
            for table, kind in ((outer.consts, "const"), (outer.statics, "static"), (outer.inner, "class")):
                if name in table:
                    return outer, kind, table[name] if kind != "class" else None
        return None

    def identifier(self, name):
        scope = self.local(name)
        if scope is not None:
            return E(safe(name), scope[name], "local")
        found = self.member(name)
        if found:
            cls, kind, type = found
            if kind == "var":
                if name == self.property:
                    return E(f"self._{name}", type, "member")
                return E(f"self.{safe(name)}", type, "member")
            if kind == "const" and name in cls.scripts:
                return E(f"G.{cls.scripts[name]}", None, "global")
            if kind in ("static", "const", "class"):
                return E(f"{self.ref(cls)}.{safe(name)}", type, "static")
            if kind == "signal":
                return E(f"self.{safe(name)}", None, "member")
            if type[1]:
                return E(f"{self.ref(cls)}.{safe(name)}", None, "static")
            return E(f'G.method(self, "{name}")', None, "method")
        if name in BUILTIN_FUNCTIONS:
            return E(f"G.{safe(name)}", None, "builtin")
        if name in ("PI", "TAU", "INF", "NAN"):
            return E(f"G.{name}", "float", "global")
        if name in self.project or name[0].isupper():
            return E(f"G.{safe(name)}", None, "global")
        return E(f"self.{safe(name)}", None, "property")

    def ref(self, cls):
        return "C" if cls is self.classes[0] else (cls.name if cls in self.classes else f"G.{cls.name}")

    # --- expressions
    def truth(self, e):
        if e.type == "bool":
            return e.lua
        if e.type in ("int", "float"):
            return f"({e.lua} ~= 0)"
        return f"G.truthy({e.lua})"

    def expression(self, least=0):
        left = self.binary(least)
        if least == 0 and self.test("if"):
            self.next()
            condition = self.truth(self.binary(0))
            self.expect("else")
            right = self.expression()
            type = left.type if left.type == right.type else (
                "float" if {left.type, right.type} == {"int", "float"} else None)
            if left.type in ("int", "float", "String") or left.type in VALUE_TYPES or left.kind == "new":
                return E(f"({condition} and {left.lua} or {right.lua})", type)
            return E(f"G.pick({condition}, function() return {left.lua} end, function() return {right.lua} end)", type)
        return left

    def binary(self, least):
        left = self.unary()
        while True:
            t = self.peek()
            if t.first and self.depth == 0 or t.kind not in ("op", "kw"):
                return left
            op = t.value
            if op == "not" and self.peek(1).value == "in":
                if 4 <= least:
                    return left
                self.next(), self.next()
                right = self.binary(4)
                left = E(f"(not G.contains({right.lua}, {left.lua}))", "bool")
                continue
            if op == "is":
                if 12 <= least:
                    return left
                self.next()
                negative = bool(self.accept("not"))
                type = self.type_name()
                left = E(f'{"(not " if negative else ""}G.is({left.lua}, "{type}"){")" if negative else ""}', "bool")
                continue
            if op == "as":
                if 3 <= least:
                    return left
                self.next()
                type = self.type_name()
                left = E(f'G.as({left.lua}, "{type}")', type)
                continue
            power = BINARY.get(op)
            if not power or power <= least:
                return left
            self.next()
            right = self.binary(power)
            left = self.operation(op, left, right)

    def operation(self, op, a, b):
        number = ("int", "float")
        both = a.type in number and b.type in number
        mixed = "float" if "float" in (a.type, b.type) else "int"
        if op in ("and", "&&", "or", "||"):
            word = "and" if op in ("and", "&&") else "or"
            return E(f"({self.truth(a)} {word} {self.truth(b)})", "bool")
        if op in ("==", "!="):
            return E(f"({a.lua} {'==' if op == '==' else '~='} {b.lua})", "bool")
        if op in ("<", ">", "<=", ">="):
            return E(f"({a.lua} {op} {b.lua})", "bool")
        if op == "in":
            return E(f"G.contains({b.lua}, {a.lua})", "bool")
        if op == "+":
            if "String" in (a.type, b.type):
                return E(f"({a.lua} .. {b.lua})", "String")
            if both or a.type in VALUE_TYPES or b.type in VALUE_TYPES:
                return E(f"({a.lua} + {b.lua})", mixed if both else a.type)
            if "float" in (a.type, b.type):
                return E(f"({a.lua} + {b.lua})", "float")
            return E(f"G.add({a.lua}, {b.lua})")
        if op in ("-", "*"):
            type = mixed if both else (a.type if a.type in VALUE_TYPES else b.type if b.type in VALUE_TYPES else None)
            return E(f"({a.lua} {op} {b.lua})", type)
        if op == "/":
            if "float" in (a.type, b.type) or a.type in VALUE_TYPES:
                return E(f"({a.lua} / {b.lua})", a.type if a.type in VALUE_TYPES else "float" if both else None)
            return E(f"G.div({a.lua}, {b.lua})", "int" if both else None)
        if op == "%":
            if a.type == "String":
                return E(f"G.format({a.lua}, {b.lua})", "String")
            return E(f"G.mod({a.lua}, {b.lua})", a.type if both else None)
        if op == "**":
            return E(f"G.pow({a.lua}, {b.lua})", mixed if both else None)
        return E(f"({a.lua} {'~' if op == '^' else op} {b.lua})", "int")

    def unary(self):
        t = self.peek()
        accept = lambda value: t.kind in ("op", "kw") and t.value == value and self.next()
        if accept("not") or accept("!"):
            e = self.binary(3)
            return E(f"(not {self.truth(e)})", "bool")
        if accept("-"):
            e = self.binary(12)
            if e.kind == "literal":
                return E(f"-{e.lua}", e.type, "literal")
            return E(f"(-{e.lua})", e.type)
        if accept("+"):
            return self.binary(12)
        if accept("~"):
            return E(f"(~{self.binary(12).lua})", "int")
        if accept("await"):
            e = self.binary(12)
            return E(f"G.await({e.lua})")
        return self.postfix(self.primary())

    def arguments(self, close):
        """Expressions up to the closing bracket."""
        self.depth += 1
        args = []
        while not self.accept(close):
            args.append(self.expression())
            if not self.accept(","):
                self.expect(close)
                break
        self.depth -= 1
        return args

    def primary(self):
        t = self.next()
        v = t.value
        if t.kind == "num":
            v = v.replace("_", "")
            if v.startswith("0b"):
                return E(str(int(v, 2)), "int", "literal")
            if v.startswith("0x") or v.isdigit():
                return E(v, "int", "literal")
            if v.endswith("."):
                v += "0"
            return E("0" + v if v[0] == "." else v, "float", "literal")
        if t.kind == "str":
            return E(string(v), "String", "string")
        if t.kind == "node":
            path = v[1:].strip('"')
            path = ("%" if v[0] == "%" else "") + path
            return E(f'self:get_node("{path}")')
        if v == "(":
            self.depth += 1
            e = self.expression()
            self.expect(")")
            self.depth -= 1
            call = re.match(r"[A-Za-z_][\w.:]*\(", e.lua)
            if call and e.lua.endswith(")") and balanced(e.lua[call.end():-1]):
                return E(e.lua, e.type, "call")
            return E(f"({e.lua})", e.type)
        if v == "[":
            args = self.arguments("]")
            if len(args) > 180:
                rows = [", ".join(a.lua for a in args[i:i + 100]) for i in range(0, len(args), 100)]
                return E("G.array_of({" + "}, {".join(rows) + "})", "Array", "new")
            return E("G.array(" + ", ".join(a.lua for a in args) + ")", "Array", "new")
        if v == "{":
            return self.dictionary()
        if v == "func":
            return self.lambda_()
        if v in ("true", "false"):
            return E(v, "bool")
        if v == "null":
            return E("nil")
        if v == "self":
            return E("self", None, "self")
        if v == "super":
            if self.accept("."):
                method = self.name()
            else:
                method = self.function
            self.expect("(")
            args = self.arguments(")")
            base = f"{self.ref(self.classes[-1])}.super"
            return E(f'G.super({base}, "{method}")({", ".join(["self"] + [a.lua for a in args])})')
        if t.kind == "id":
            if self.test("("):
                return self.call(v)
            return self.identifier(v)
        self.at -= 1
        self.fail("expected a value")

    def call(self, name):
        self.next()
        args = self.arguments(")")
        text = ", ".join(a.lua for a in args)
        scope = self.local(name)
        if scope is None:
            found = self.member(name)
            if found and found[1] == "func":
                cls, _, (type, static) = found
                if static:
                    return E(f"{self.ref(cls)}.{safe(name)}({text})", type, "call")
                return E(f"self:{safe(name)}({text})", type, "call")
            if name in VALUE_TYPES:
                return E(f"G.{name}({text})", name, "new")
            if name in BUILTIN_FUNCTIONS:
                type = RESULT.get(name)
                if name in ("min", "max", "clamp", "abs", "sign", "floor", "ceil", "round", "lerp", "snapped", "pow"):
                    types = {a.type for a in args}
                    if types <= {"int", "float"}:
                        type = "float" if "float" in types or name in ("lerp", "pow") else "int"
                if name == "float" and args and args[0].type == "float":
                    return E(args[0].lua, "float")
                return E(f"G.{safe(name)}({text})", type, "call")
            return E(f"self:{safe(name)}({text})", "bool" if name in BOOL_METHODS else None, "call")
        return E(f"{safe(name)}({text})", None, "call")

    def dictionary(self):
        self.depth += 1
        pairs = []
        while not self.accept("}"):
            if self.peek().kind == "id" and self.peek(1).value == "=":
                key = string('"' + self.next().value + '"')
                self.next()
            else:
                key = self.expression().lua
                self.expect(":")
            pairs.append((key, self.expression().lua))
            if not self.accept(","):
                self.expect("}")
                break
        self.depth -= 1
        if len(pairs) > 100:
            rows = [", ".join(f"{k}, {v}" for k, v in pairs[i:i + 60]) for i in range(0, len(pairs), 60)]
            return E("G.dict_of({n = " + "}, {n = ".join(
                f"{2 * len(pairs[i * 60:i * 60 + 60])}, {row}" for i, row in enumerate(rows)) + "})", "Dictionary", "new")
        return E("G.dict(" + ", ".join(f"{k}, {v}" for k, v in pairs) + ")", "Dictionary", "new")

    def postfix(self, e):
        while True:
            if self.accept("."):
                name = self.name()
                if self.test("("):
                    self.next()
                    args = self.arguments(")")
                    e = self.method(e, name, args)
                else:
                    known = {"x": "float", "y": "float", "z": "float"}.get(name) if e.type in (
                        "Vector2", "Vector3", "Color") else None
                    found = self.project.get(e.lua.removeprefix("G.")) if e.kind == "global" else None
                    if found:
                        if name in found.scripts:
                            e = E(f"G.{found.scripts[name]}", None, "global")
                            continue
                        if name in found.consts or name in found.statics:
                            known = found.consts.get(name) or found.statics.get(name)
                        elif name in found.funcs:
                            e = E(f"{e.lua}.{safe(name)}", None, "function")
                            continue
                    e = E(f"{e.lua}.{safe(name)}", known, "attribute", (e, name))
            elif self.accept("["):
                self.depth += 1
                index = self.expression()
                self.expect("]")
                self.depth -= 1
                if index.lua.startswith("-") or e.type == "String":
                    e = E(f"G.at({e.lua}, {index.lua})", None, "index", (e, index))
                else:
                    e = E(f"{e.lua}[{index.lua}]", None, "index", (e, index))
            elif self.test("(") and e.kind != "literal":
                self.next()
                args = self.arguments(")")
                e = E(f"{e.lua}({', '.join(a.lua for a in args)})", None, "call")
            else:
                return e

    def method(self, e, name, args):
        if name in ("connect", "disconnect", "is_connected", "tween_callback", "bind", "add_do_method"):
            args = [E(f'G.method({a.parts[0].lua}, "{a.parts[1]}")') if a.kind == "attribute"
                    else E('G.method(self, "queue_free")') if a.lua == "self.queue_free" else a for a in args]
        if name in ("bind", "call_deferred") and e.kind == "attribute":
            e = E(f'G.method({e.parts[0].lua}, "{e.parts[1]}")')
        text = ", ".join(a.lua for a in args)
        rest = ", " + text if text else ""
        type = "bool" if name in BOOL_METHODS else None
        if name in ("length", "size", "to_int", "find", "count"):
            type = "float" if name == "length" and e.type in VALUE_TYPES else "int" if name != "length" else None
        if name in ("to_upper", "to_lower", "strip_edges", "replace", "substr", "capitalize", "join", "trim_prefix",
                    "trim_suffix", "pad_zeros", "lpad", "rpad"):
            type = "String"
        if e.kind == "global" or e.kind == "static" and not e.lua.startswith("self"):
            found = self.project.get(e.lua.removeprefix("G."))
            result = found.funcs.get(name, (None,))[0] if found else None
            if name == "new" and e.kind != "attribute":
                return E(f"{e.lua}.new({text})", None, "new")
            if e.kind == "global":
                return E(f"{e.lua}.{safe(name)}({text})", result, "call")
        if name == "call_deferred" and e.kind == "self":
            return E(f"G.call_deferred(self{rest})")
        if name in COMMON:
            return E(f"G.M.{safe(name)}({e.lua}{rest})", type, "call")
        left = f"({e.lua})" if e.kind in ("string", "new", "literal") else e.lua
        return E(f"{left}:{safe(name)}({text})", type, "call")

    def type_name(self):
        name = self.name()
        while self.accept("."):
            name = self.name()
        if self.accept("["):
            self.depth += 1
            while not self.accept("]"):
                self.next()
            self.depth -= 1
        return name

    def parameters(self):
        self.expect("(")
        self.depth += 1
        names = []
        while not self.accept(")"):
            name, type, default = self.name(), None, None
            if self.accept(":"):
                type = self.type_name()
                if self.accept("="):
                    default = self.expression()
            elif self.accept(":="):
                default = self.expression()
                type = default.type
            elif self.accept("="):
                default = self.expression()
            names.append((name, type, default))
            if not self.accept(","):
                self.expect(")")
                break
        self.depth -= 1
        type = None
        if self.accept("->"):
            type = self.type_name()
        return names, type

    def body(self, names, indent):
        """The block of a function. Returns whether it waits for something."""
        self.scopes.append({name: type for name, type, _ in names})
        for name, _, default in names:
            if default and default.lua != "nil":
                self.emit(f"if {safe(name)} == nil then {safe(name)} = {default.lua} end")
        start = self.at
        self.block(indent)
        self.scopes.pop()
        waits, nested = False, 0
        for t in self.tokens[start:self.at]:
            if t.value == "func" and t.kind == "kw":
                nested = 1
            if t.value == "await" and t.kind == "kw" and not nested:
                waits = True
        # A function with a lambda and an `await` is rare enough to always count as waiting.
        return waits or nested and any(t.value == "await" and t.kind == "kw" for t in self.tokens[start:self.at])

    def lambda_(self):
        line = self.at - 1
        while not self.tokens[line].first:
            line -= 1
        column = self.tokens[line].col
        if self.peek().kind == "id":
            self.next()
        names, _ = self.parameters()
        self.expect(":")
        outer, self.out = self.out, []
        depth, self.depth = self.depth, 0
        level, self.level = self.level, self.level + 1
        waits = self.body(names, column)
        inner, self.out, self.depth, self.level = self.out, outer, depth, level
        params = ", ".join(safe(n) for n, _, _ in names)
        end = "\t" * level
        text = f"function({params})\n" + "\n".join(inner) + f"\n{end}end"
        return E(f"G.async({text})" if waits else text, None, "new")

    # --- statements
    def block(self, parent):
        """Everything after a `:`, on the same line or indented deeper than the line it belongs to."""
        self.scopes.append({})
        first = self.peek()
        if not first.first:
            while not self.ends() and self.peek().value not in (")", "]", "}", ","):
                self.statement()
                if not self.accept_semicolon():
                    break
        else:
            indent = first.col
            if indent > parent:
                while self.peek().col == indent and self.peek().first or self.semicolon:
                    self.semicolon = False
                    self.statement()
                    if self.accept_semicolon():
                        self.semicolon = True
                    elif not self.peek().first:
                        break
        self.scopes.pop()

    semicolon = False

    def accept_semicolon(self):
        if self.peek().value == ";":
            self.next()
            return not self.peek().first
        return False

    def condition(self):
        e = self.truth(self.expression())
        self.expect(":")
        return e[1:-1] if e[0] == "(" and balanced(e[1:-1]) else e

    def nested(self, owner):
        self.level += 1
        self.block(owner)
        self.level -= 1

    def column(self, token):
        """Where the line of a token starts."""
        at = self.tokens.index(token)
        while not self.tokens[at].first:
            at -= 1
        return self.tokens[at].col

    def statement(self):
        t = self.peek()
        v = t.value if t.kind == "kw" else None
        if t.kind == "ann":
            self.next()
            if self.test("("):
                self.next()
                self.arguments(")")
            return
        if v == "pass":
            self.next()
        elif v == "var" or v == "const":
            self.next()
            name = self.name()
            type, value = self.declaration()
            self.emit(f"local {safe(name)}" + (f" = {value.lua}" if value else ""))
            self.declare(name, type)
        elif v == "return":
            self.next()
            if self.ends() or self.peek().value in (")", "]", "}", ","):
                self.emit("do return end")
            else:
                self.emit(f"do return {self.expression().lua} end")
        elif v == "if":
            self.next()
            self.emit(f"if {self.condition()} then")
            col = self.column(t)
            self.nested(col)
            while self.peek().value == "elif" and self.peek().first and (self.peek().col == col or not t.first):
                self.next()
                self.emit(f"elseif {self.condition()} then")
                self.nested(col)
            if self.peek().value == "else" and self.peek().first and (self.peek().col == col or not t.first):
                self.next()
                self.expect(":")
                self.emit("else")
                self.nested(col)
            self.emit("end")
        elif v in ("for", "while"):
            self.next()
            if v == "while":
                self.emit(f"while {self.condition()} do")
                variables = {}
            else:
                name, type = self.name(), None
                if self.accept(":"):
                    type = self.type_name()
                self.expect("in")
                e = self.expression()
                self.expect(":")
                span = re.fullmatch(r"G\.range\((.*)\)", e.lua, re.S)
                pieces = top_commas(span.group(1)) if span else None
                if pieces and len(pieces) < 3:
                    first, last = (["0"] + pieces)[-2:]
                    self.emit(f"for {safe(name)} = {first}, {last} - 1 do")
                    type = "int"
                elif pieces:
                    self.emit(f"for _, {safe(name)} in G.each({e.lua}) do")
                    type = "int"
                elif e.type == "int":
                    self.emit(f"for {safe(name)} = 0, {e.lua} - 1 do")
                    type = "int"
                else:
                    self.emit(f"for _, {safe(name)} in G.each({e.lua}) do")
                variables = {name: type}
            self.labels += 1
            label = self.labels
            self.loops.append([label, False])
            self.scopes.append(variables)
            self.level += 1
            self.emit("do")
            at = len(self.out) - 1
            self.nested(self.column(t))
            used = self.loops.pop()[1]
            if used:
                self.emit("end")
                self.emit(f"::continue_{label}::")
            else:
                self.out.pop(at)
                self.out[at:] = [line[1:] if line.startswith("\t") else line for line in self.out[at:]]
            self.level -= 1
            self.scopes.pop()
            self.emit("end")
        elif v == "break":
            self.next()
            self.emit("break")
        elif v == "continue":
            self.next()
            self.loops[-1][1] = True
            self.emit(f"goto continue_{self.loops[-1][0]}")
        elif v == "match":
            self.match()
        else:
            self.assignment()

    loops = []

    def match(self):
        self.next()
        subject = self.expression()
        self.expect(":")
        self.labels += 1
        name = f"case_{self.labels}"
        self.emit(f"local {name} = {subject.lua}")
        indent, word = self.peek().col, "if"
        while self.peek().first and self.peek().col == indent and self.peek().kind != "end":
            tests, everything = [], False
            while True:
                if self.peek().value == "_" or self.peek().value == "var":
                    everything = True
                    if self.next().value == "var":
                        self.next()
                else:
                    tests.append(f"{name} == {self.binary(0).lua}")
                if not self.accept(","):
                    break
            self.expect(":")
            if everything:
                self.emit("else" if word == "elseif" else "do")
            else:
                self.emit(f"{word} {' or '.join(tests)} then")
            word = "elseif"
            self.nested(indent)
        if word == "elseif":
            self.emit("end")

    def declaration(self):
        """`: Type = value`, `:= value` or `= value` after a name."""
        type, value, guessed = None, None, False
        if self.accept(":="):
            value = self.expression()
            type = value.type
        else:
            if self.accept(":"):
                type = self.type_name()
            if self.accept("="):
                value = self.expression()
        if value and type == "float" and value.type != "float":
            value = E(value.lua + ".0" if value.kind == "literal" else f"G.float({value.lua})", "float")
        if value and type == "int" and value.type not in ("int",):
            value = E(f"G.int({value.lua})", "int")
        if value and type == "String" and value.type != "String":
            value = E(f"G.String({value.lua})", "String")
        if not value and type:
            value = {"int": "0", "float": "0.0", "bool": "false", "String": '""', "Array": "G.array()",
                     "Dictionary": "G.dict()"}.get(type) or (
                f"G.{type}()" if type in VALUE_TYPES or (type.startswith("Packed") and type.endswith("Array")) else None)
            value = value and E(value, type)
        return type, value

    def assignment(self):
        target = self.binary(0)
        t = self.peek()
        if t.kind != "op" or t.first and self.depth == 0 or t.value not in (
                "=", "+=", "-=", "*=", "/=", "%=", "|=", "&=", "**=", "^="):
            if self.test("if"):  # A lone conditional expression.
                self.next()
                condition = self.truth(self.binary(0))
                self.expect("else")
                right = self.expression()
                self.emit(f"if {condition} then {target.lua} else {right.lua} end")
                return
            if (target.kind == "call" or target.lua.endswith(")")) and target.lua[0] != "(":
                self.emit(target.lua)
            else:
                self.emit(f"local _ = {target.lua}")
            return
        self.next()
        value = self.expression()
        if t.value != "=":
            value = self.operation(t.value[:-1], E(target.lua, target.type), value)
        if target.type == "float" and value.type != "float":
            value = E(value.lua + ".0" if value.kind == "literal" and value.type == "int" else f"G.float({value.lua})", "float")
        elif target.type == "int" and value.type != "int":
            value = E(f"G.int({value.lua})", "int")
        lua = value.lua
        if lua[0] == "(" and balanced(lua[1:-1]):
            lua = lua[1:-1]
        self.store(target, lua)

    def store(self, target, lua):
        # A part of a vector or a colour: the whole value is replaced.
        if target.kind == "attribute" and target.parts[1] in ("x", "y", "z", "w", "r", "g", "b", "a", "position", "size",
                                                              "origin", "basis") and target.parts[0].kind != "self":
            base = target.parts[0]
            if base.kind in ("local", "member", "property", "attribute", "index", "static"):
                self.store(base, f'G.with({base.lua}, "{target.parts[1]}", {lua})')
                return
        if target.lua.startswith("G.at("):
            base, index = target.parts
            self.emit(f"G.set_at({base.lua}, {index.lua}, {lua})")
            return
        self.emit(f"{target.lua} = {lua}")

    # --- classes
    def scan(self, indent=0):
        """Collects the names of a class before its code is read."""
        cls = Class(os.path.basename(self.path)[:-3], "Node")
        self.scan_class(cls, 0, indent)
        return cls

    def scan_class(self, cls, at, indent):
        tokens = self.tokens
        depth = 0
        while tokens[at].kind != "end":
            t = tokens[at]
            if t.first and depth == 0 and t.col < indent:
                return at
            if t.first and depth == 0 and t.col == indent:
                i = at
                while tokens[i].kind == "ann":
                    i += 1
                    if tokens[i].value == "(":
                        while tokens[i].value != ")":
                            i += 1
                        i += 1
                static = tokens[i].value == "static"
                if static:
                    i += 1
                word, name = tokens[i].value, tokens[i + 1].value
                if word == "class_name":
                    cls.name = name
                if word == "extends" or tokens[i + 2].value == "extends" and word == "class_name":
                    k = i + 1 if word == "extends" else i + 3
                    cls.base = tokens[k].value.strip('"')
                if word in ("var", "const"):
                    type = None
                    if tokens[i + 2].value == ":":
                        type = tokens[i + 3].value
                    elif tokens[i + 2].value == ":=" or word == "const" and tokens[i + 2].value == "=":
                        first, second = tokens[i + 3], tokens[i + 4]
                        if first.value == "-":
                            first, second = second, tokens[i + 5]
                        if second.first:
                            type = {"num": "int" if first.value.isdigit() else "float", "str": "String"}.get(first.kind)
                            if first.value in ("true", "false"):
                                type = "bool"
                        elif first.value in VALUE_TYPES:
                            type = first.value
                    (cls.consts if word == "const" else cls.statics if static else cls.vars)[name] = type
                    line = [x.value for x in tokens[i:i + 8]]
                    if "preload" in line:
                        script = re.fullmatch(r"res://(?:.*/)?(\w+)\.gd", line[line.index("preload") + 2].strip('"')) \
                            if len(line) > line.index("preload") + 2 else None
                        if script:
                            cls.scripts[name] = script.group(1)
                if word == "signal":
                    cls.signals.append(name)
                if word == "enum":
                    if tokens[i + 1].value == "{":
                        k = i + 2
                        while tokens[k].value != "}":
                            if tokens[k].kind == "id" and tokens[k - 1].value in ("{", ","):
                                cls.consts[tokens[k].value] = "int"
                            k += 1
                    else:
                        cls.consts[name] = None
                if word == "func":
                    k, d = i + 2, 0
                    while True:
                        d += {"(": 1, ")": -1}.get(tokens[k].value, 0)
                        k += 1
                        if d == 0:
                            break
                    type = tokens[k + 1].value if tokens[k].value == "->" else None
                    cls.funcs[name] = (type, static)
                if word == "class":
                    inner = Class(name, "RefCounted")
                    k = i + 2
                    if tokens[k].value == "extends":
                        inner.base = tokens[k + 1].value
                    while not tokens[k].first:
                        k += 1
                    cls.inner[name] = inner
                    at = self.scan_class(inner, k, tokens[k].col)
                    continue
            depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(t.value, 0) if t.kind == "op" else 0
            at += 1
        return at

    def class_body(self, cls, indent):
        self.classes.append(cls)
        me = self.ref(cls)
        fields, ready = [], []
        self.scopes.append({})
        while self.peek().col == indent and self.peek().kind != "end":
            onready = False
            while self.peek().kind == "ann":
                onready |= self.next().value == "@onready"
                if self.test("("):
                    self.next()
                    self.arguments(")")
                if self.peek().first and self.peek().col < indent:
                    break
            if self.peek().kind == "end":
                break
            static = bool(self.peek().value == "static" and self.next())
            t = self.next()
            word = t.value
            if word in ("class_name",):
                self.name()
                if self.accept("extends"):
                    self.type_name()
            elif word == "extends":
                self.next() if self.peek().kind == "str" else self.type_name()
            elif word == "signal":
                name = self.name()
                if self.test("("):
                    self.parameters()
                fields.append(f'self.{safe(name)} = G.Signal("{name}")')
            elif word in ("var", "const"):
                name = self.name()
                self.level += 1
                _, value = self.declaration()
                self.level -= 1
                accessors = self.accept(":")
                if word == "const" or static:
                    self.emit(f"{me}.{safe(name)} = {value.lua if value else 'nil'}")
                elif accessors:
                    if value:
                        fields.append(f"self._{name} = {value.lua}")
                    cls.vars["_" + name] = cls.vars[name]
                    self.accessors(me, name, indent)
                elif value:
                    (ready if onready else fields).append(f"self.{safe(name)} = {value.lua}")
            elif word == "enum":
                name = self.name() if self.peek().kind == "id" else None
                self.expect("{")
                self.depth += 1
                number, pairs = 0, []
                while not self.accept("}"):
                    key = self.name()
                    if self.accept("="):
                        number = int(self.expression().lua)
                    pairs.append((key, number))
                    number += 1
                    self.accept(",")
                self.depth -= 1
                if name:
                    self.emit(f"{me}.{name} = G.dict(" + ", ".join(f'"{k}", {n}' for k, n in pairs) + ")")
                else:
                    for k, n in pairs:
                        self.emit(f"{me}.{k} = {n}")
            elif word == "func":
                self.function = name = self.name()
                names, type = self.parameters()
                self.expect(":")
                outer, self.out = self.out, []
                self.level += 1
                waits = self.body(names, indent)
                self.level -= 1
                inner, self.out = self.out, outer
                params = [safe(n) for n, _, _ in names]
                if not static:
                    params.insert(0, "self")
                self.emit("")
                head = f"function({', '.join(params)})"
                self.emit(f"{me}.{safe(name)} = {'G.async(' if waits else ''}{head}")
                self.out += inner
                self.emit("end" + (")" if waits else ""))
            elif word == "class":
                name = self.name()
                if self.accept("extends"):
                    self.type_name()
                self.expect(":")
                inner = cls.inner[name]
                self.emit("")
                self.emit(f'local {name} = G.class("{name}", "{inner.base}")')
                self.emit(f"{me}.{name} = {name}")
                self.scopes.append({name: None})
                self.class_body(inner, self.peek().col)
                self.scopes.pop()
            elif word == ";" or word == "pass":
                pass
            else:
                self.at -= 1
                self.fail("unknown declaration")
        self.scopes.pop()
        self.emit("")
        self.emit(f"function {me}.fields(self)")
        for line in fields:
            self.emit("\t" + line)
        self.emit("end")
        if ready:
            self.emit(f"function {me}.onready(self)")
            for line in ready:
                self.emit("\t" + line)
            self.emit("end")
        self.classes.pop()

    def accessors(self, me, name, indent):
        """`set(value):` and `get:` of a variable, which is stored under the name with a `_`."""
        while self.peek().value in ("set", "get") and self.peek().col > indent:
            t = self.next()
            names = self.parameters()[0] if t.value == "set" else []
            self.expect(":")
            outer, self.out = self.out, []
            self.level += 1
            self.property = name
            self.body(names, t.col)
            self.property = None
            self.level -= 1
            inner, self.out = self.out, outer
            self.emit("")
            self.emit(f'{me}.{t.value}_property.{name} = function({", ".join(["self"] + [safe(n) for n, _, _ in names])})')
            self.out += inner
            self.emit("end")

    property = None

    def translate(self, cls):
        self.emit(f"-- {os.path.basename(self.path)} in Lua, made by tools/gd2lua. Change it there or by hand, not both.")
        self.emit("local G = ...")
        self.emit(f'local C = G.class("{cls.name}", "{os.path.basename(cls.base)}")')
        self.class_body(cls, 0)
        if self.peek().kind != "end":
            self.fail("unexpected indentation")
        self.emit("return C")
        return "\n".join(self.out) + "\n"


def string(literal):
    if literal[0] in "&^r":
        raw = literal[0] == "r"
        literal = literal[1:]
        if raw:
            literal = literal.replace("\\", "\\\\")
    body = literal[3:-3] if literal.startswith('"""') else literal[1:-1]
    body = re.sub(r"\\u([0-9a-fA-F]{4})", lambda m: chr(int(m.group(1), 16)), body)
    body = body.replace("\\'", "'").replace("\\/", "/").replace("\n", "\\n")
    body = re.sub(r'(?<!\\)((?:\\\\)*)"', r'\1\\"', body) if literal[0] == "'" or literal.startswith('"""') else body
    return f'"{body}"'


def balanced(text):
    depth, quote, i = 0, False, 0
    while i < len(text):
        c = text[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == '"':
                quote = False
        elif c == '"':
            quote = True
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return False
        i += 1
    return depth == 0


def top_commas(text):
    pieces, depth, start = [], 0, 0
    for i, c in enumerate(text):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return None
        elif c == "," and depth == 0:
            pieces.append(text[start:i])
            start = i + 1
    return pieces + [text[start:].strip()]


def main():
    out, files = sys.argv[1], sys.argv[2:]
    os.makedirs(out, exist_ok=True)
    project, units = {}, []
    for path in files:
        unit = Translator(path, project)
        cls = unit.scan()
        project[cls.name] = cls
        project[os.path.basename(path)[:-3]] = cls
        units.append((unit, cls))
    for unit, cls in units:
        unit.loops = []
        text = unit.translate(cls)
        with open(os.path.join(out, os.path.basename(unit.path)[:-3] + ".lua"), "w", encoding="utf-8") as f:
            f.write(text)
    # Which file has which class.
    with open(os.path.join(out, "classes.lua"), "w", encoding="utf-8") as f:
        f.write("return {\n")
        for name, cls in sorted(project.items()):
            f.write(f'\t{name} = "{next(os.path.basename(u.path)[:-3] for u, c in units if c is cls)}.lua",\n')
        f.write("}\n")


if __name__ == "__main__":
    main()
