"""Bounded structural parsing of the ten emitted compiler containers.

This checks container tables/regions, architecture and declared import ABI. It is
NOT an instruction/type validator, signature verifier, OS loader, or execution proof.
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import Enum
import struct


class TargetFormatError(ValueError):
    """A malformed/unsupported emitted container or wrong expected target."""


class Container(Enum):
    MACHO = "mach-o64"
    FAT = "fat-mach-o32"
    ELF = "elf64"
    PE = "pe32+"
    WASM = "webassembly-1"


class Architecture(Enum):
    ARM64 = "arm64"
    X86_64 = "x86_64"
    RISCV64 = "riscv64"
    WASM32 = "wasm32"


class ABI(Enum):
    MACOS = "macos"
    ELF_SYSV = "elf-sysv-static"
    WINDOWS = "windows-console"
    BARE_WASM = "bare-wasm"
    WASI = "wasi-preview1"


@dataclass(frozen=True)
class Region:
    offset: int
    size: int
    name: str


@dataclass(frozen=True)
class Import:
    module: str
    name: str
    kind: str = "function"


@dataclass(frozen=True)
class ParsedTarget:
    container: Container
    architectures: tuple[Architecture, ...]
    abi: ABI
    regions: tuple[Region, ...]
    imports: tuple[Import, ...] = ()


@dataclass(frozen=True)
class ExpectedTarget:
    filename: str
    container: Container
    architectures: tuple[Architecture, ...]
    abi: ABI


EXPECTED_TARGETS = (
    ExpectedTarget("ultrac-macos-arm64", Container.MACHO, (Architecture.ARM64,), ABI.MACOS),
    ExpectedTarget("ultrac-macos-x86_64", Container.MACHO, (Architecture.X86_64,), ABI.MACOS),
    ExpectedTarget("ultrac-macos-universal", Container.FAT, (Architecture.ARM64, Architecture.X86_64), ABI.MACOS),
    ExpectedTarget("ultrac-linux-arm64", Container.ELF, (Architecture.ARM64,), ABI.ELF_SYSV),
    ExpectedTarget("ultrac-linux-x86_64", Container.ELF, (Architecture.X86_64,), ABI.ELF_SYSV),
    ExpectedTarget("ultrac-linux-riscv64", Container.ELF, (Architecture.RISCV64,), ABI.ELF_SYSV),
    ExpectedTarget("ultrac-windows-x86_64.exe", Container.PE, (Architecture.X86_64,), ABI.WINDOWS),
    ExpectedTarget("ultrac-windows-arm64.exe", Container.PE, (Architecture.ARM64,), ABI.WINDOWS),
    ExpectedTarget("ultrac.wasm", Container.WASM, (Architecture.WASM32,), ABI.BARE_WASM),
    ExpectedTarget("ultrac.wasi.wasm", Container.WASM, (Architecture.WASM32,), ABI.WASI),
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise TargetFormatError(message)


def power_of_two(value: int) -> bool:
    return value > 0 and value & (value - 1) == 0


def ascii_name(raw: bytes, label: str) -> str:
    try:
        return raw.decode("ascii")
    except UnicodeDecodeError as error:
        raise TargetFormatError(f"{label}: invalid ASCII name") from error


class Reader:
    def __init__(self, data: bytes, label: str, start: int = 0, end: int | None = None):
        self.data = data
        self.label = label
        self.start = start
        self.end = len(data) if end is None else end
        require(0 <= self.start <= self.end <= len(data), f"{label}: invalid region")
        self.pos = start
        self.regions: list[Region] = []

    @property
    def remaining(self) -> int:
        return self.end - self.pos

    def span(self, offset: int, size: int, name: str) -> Region:
        require(self.start <= offset <= self.end and 0 <= size <= self.end - offset,
                f"{self.label}: truncated/out-of-bounds {name}")
        region = Region(offset, size, name)
        self.regions.append(region)
        return region

    def unpack(self, fmt: str, offset: int, name: str):
        self.span(offset, struct.calcsize(fmt), name)
        return struct.unpack_from(fmt, self.data, offset)

    def table(self, offset: int, count: int, stride: int, name: str) -> None:
        # Check multiplication/count bounds BEFORE looping or touching a table entry.
        require(stride > 0 and self.start <= offset <= self.end and
                0 <= count <= (self.end - offset) // stride, f"{self.label}: invalid {name} count/bounds")
        self.span(offset, count * stride, name)

    def take(self, size: int, name: str) -> bytes:
        region = self.span(self.pos, size, name)
        self.pos += size
        return self.data[region.offset:region.offset + region.size]

    def byte(self) -> int:
        return self.take(1, "byte")[0]

    def uleb(self) -> int:
        value = 0
        for i in range(5):
            byte = self.byte()
            require(i < 4 or byte & 0xF0 == 0, f"{self.label}: invalid u32 varint")
            value |= (byte & 0x7F) << (i * 7)
            if byte < 0x80:
                return value
        raise TargetFormatError(f"{self.label}: unterminated u32 varint")

    def sleb(self, bits: int) -> int:
        value = shift = 0
        for _ in range((bits + 6) // 7):
            byte = self.byte()
            value |= (byte & 0x7F) << shift
            shift += 7
            if byte < 0x80:
                if byte & 0x40:
                    value -= 1 << shift
                require(-(1 << (bits - 1)) <= value < (1 << (bits - 1)),
                        f"{self.label}: overflowing signed varint")
                return value
        raise TargetFormatError(f"{self.label}: unterminated signed varint")

    def count(self, minimum_entry_bytes: int = 1) -> int:
        count = self.uleb()
        require(count <= self.remaining // minimum_entry_bytes, f"{self.label}: invalid vector count")
        return count

    def name(self) -> str:
        raw = self.take(self.uleb(), "UTF-8 name")
        try:
            return raw.decode("utf-8")
        except UnicodeDecodeError as error:
            raise TargetFormatError(f"{self.label}: invalid UTF-8 name") from error

    def cstring(self, offset: int, end: int, name: str) -> bytes:
        require(self.start <= offset < end <= self.end, f"{self.label}: invalid {name} bounds")
        terminator = self.data.find(b"\0", offset, end)
        require(terminator >= 0, f"{self.label}: unterminated {name}")
        return self.data[offset:terminator]


def architecture(machine: int, mapping: dict[int, Architecture], container: str) -> Architecture:
    require(machine in mapping, f"{container}: unsupported machine {machine:#x}")
    return mapping[machine]


def macho_signature(reader: Reader, offset: int, size: int) -> None:
    reader.span(offset, size, "code signature")
    signature = Reader(reader.data, "Mach-O signature", offset, offset + size)
    magic, length, count = signature.unpack(">III", offset, "superblob header")
    require(magic == 0xFADE0CC0 and length == size and count > 0, "Mach-O: invalid signature superblob")
    signature.table(offset + 12, count, 8, "signature index")
    found_directory = False
    for index in range(count):
        _, relative = signature.unpack(">II", offset + 12 + index * 8, "signature index entry")
        require(relative >= 12 + count * 8, "Mach-O: signature blob overlaps index")
        blob = offset + relative
        kind, blob_size = signature.unpack(">II", blob, "signature blob header")
        signature.span(blob, blob_size, "signature blob")
        require(blob_size >= 8, "Mach-O: invalid signature blob size")
        if kind != 0xFADE0C02:
            continue
        found_directory = True
        directory = Reader(reader.data, "Mach-O CodeDirectory", blob, blob + blob_size)
        directory.span(blob, 88, "CodeDirectory v0x20400 header")
        version, _, hash_off, ident_off, special, slots, code_limit = directory.unpack(">7I", blob + 8, "CodeDirectory fields")
        hash_size, hash_type, _, page_bits = directory.unpack("4B", blob + 36, "CodeDirectory hash format")
        require(version == 0x20400 and hash_size == 32 and hash_type == 2 and page_bits <= 30,
                "Mach-O: unsupported CodeDirectory layout")
        require(code_limit <= offset and slots == (code_limit + (1 << page_bits) - 1) >> page_bits,
                "Mach-O: invalid signed code range/slot count")
        require(hash_off >= 88 and ident_off >= 88 and hash_off >= special * hash_size,
                "Mach-O: invalid CodeDirectory offsets")
        directory.span(blob + hash_off - special * hash_size, (special + slots) * hash_size, "signature hash table")
        directory.cstring(blob + ident_off, blob + blob_size, "signature identifier")
    require(found_directory, "Mach-O: missing CodeDirectory")


def parse_macho(data: bytes) -> ParsedTarget:
    r = Reader(data, "Mach-O")
    magic, machine, subtype, filetype, ncmds, cmdbytes, _, _ = r.unpack("<8I", 0, "mach_header_64")
    require(magic == 0xFEEDFACF and filetype == 2, "Mach-O: expected little-endian MH_EXECUTE")
    arch = architecture(machine, {0x0100000C: Architecture.ARM64, 0x01000007: Architecture.X86_64}, "Mach-O")
    require(subtype == (0 if arch == Architecture.ARM64 else 3), "Mach-O: unexpected CPU subtype")
    r.span(32, cmdbytes, "load commands")
    require(0 < ncmds <= cmdbytes // 8, "Mach-O: invalid load command count")
    offset = 32
    text_regions = []
    entry = None
    signature = None
    macos = False
    symbols = []
    for _ in range(ncmds):
        command, size = r.unpack("<II", offset, "load command header")
        require(size >= 8 and size % 8 == 0 and size <= 32 + cmdbytes - offset,
                "Mach-O: invalid load command bounds")
        command_reader = Reader(data, "Mach-O command", offset, offset + size)
        if command == 0x19:
            command_reader.span(offset, 72, "segment_64 header")
            vmaddr, vmsize, fileoff, filesize = command_reader.unpack("<4Q", offset + 24, "segment ranges")
            nsects, = command_reader.unpack("<I", offset + 64, "section count")
            command_reader.table(offset + 72, nsects, 80, "sections")
            require(size == 72 + nsects * 80 and filesize <= vmsize and vmaddr + vmsize <= 1 << 64,
                    "Mach-O: invalid segment/section size or address overflow")
            r.span(fileoff, filesize, "segment file bytes")
            for index in range(nsects):
                section = offset + 72 + index * 80
                addr, length, filepos, align, reloc, nreloc, flags = command_reader.unpack(
                    "<QQ5I", section + 32, "section fields")
                require(align <= 63 and vmaddr <= addr <= vmaddr + vmsize and length <= vmaddr + vmsize - addr,
                        "Mach-O: section outside virtual segment")
                file_backed = flags & 0xFF not in (1, 0xC, 0x12)
                if file_backed:
                    r.span(filepos, length, "section data")
                    require(fileoff <= filepos <= fileoff + filesize and length <= fileoff + filesize - filepos,
                            "Mach-O: section outside file segment")
                if nreloc:
                    r.table(reloc, nreloc, 8, "section relocations")
                if file_backed and data[section:section + 16].split(b"\0")[0] == b"__text":
                    require(length > 0, "Mach-O: empty text section")
                    text_regions.append((filepos, filepos + length))
        elif command == 0x80000028:
            require(size == 24 and entry is None, "Mach-O: invalid/duplicate LC_MAIN")
            entry, = command_reader.unpack("<Q", offset + 8, "entry offset")
        elif command == 0x1D:
            require(size == 16 and signature is None, "Mach-O: invalid/duplicate code signature command")
            signature = command_reader.unpack("<II", offset + 8, "signature range")
        elif command == 2:
            require(size == 24, "Mach-O: invalid symbol command")
            symoff, count, stroff, strsize = command_reader.unpack("<4I", offset + 8, "symbol table fields")
            r.table(symoff, count, 16, "symbols")
            r.span(stroff, strsize, "symbol strings")
            symbols.append((symoff, count, stroff, strsize))
        elif command in (0xE, 0xC):
            minimum = 12 if command == 0xE else 24
            command_reader.span(offset, minimum, "dynamic loader/library header")
            nameoff, = command_reader.unpack("<I", offset + 8, "load command name offset")
            require(nameoff >= minimum, "Mach-O: load name overlaps header")
            command_reader.cstring(offset + nameoff, offset + size, "load command name")
        elif command == 0x32:
            command_reader.span(offset, 24, "build version")
            platform_id, _, _, tools = command_reader.unpack("<4I", offset + 8, "build version fields")
            command_reader.table(offset + 24, tools, 8, "build tools")
            require(platform_id == 1, "Mach-O: expected macOS platform")
            macos = True
        else:
            raise TargetFormatError(f"Mach-O: unsupported emitted load command {command:#x}")
        r.regions.extend(command_reader.regions)
        offset += size
    require(offset == 32 + cmdbytes, "Mach-O: load command size/count mismatch")
    require(macos and entry is not None, "Mach-O: missing macOS executable entry")
    r.span(entry, 1, "entry code byte")
    require(any(start <= entry < end for start, end in text_regions),
            "Mach-O: entry outside validated file-backed text")
    require(signature is not None, "Mach-O: missing inline code signature")
    for symoff, count, stroff, strsize in symbols:
        for index in range(count):
            nameoff, = r.unpack("<I", symoff + index * 16, "symbol string offset")
            r.cstring(stroff + nameoff, stroff + strsize, "symbol name")
    macho_signature(r, *signature)
    return ParsedTarget(Container.MACHO, (arch,), ABI.MACOS, tuple(r.regions))


def parse_fat(data: bytes) -> ParsedTarget:
    r = Reader(data, "Fat Mach-O")
    magic, count = r.unpack(">II", 0, "fat header")
    require(magic == 0xCAFEBABE and count == 2, "Fat Mach-O: expected two 32-bit fat records")
    r.table(8, count, 20, "fat architecture table")
    slices = []
    arches = []
    for index in range(count):
        machine, subtype, offset, size, alignment = r.unpack(">5I", 8 + index * 20, "fat architecture")
        r.span(offset, size, "fat slice")
        require(offset >= 8 + count * 20 and alignment <= 30 and offset % (1 << alignment) == 0,
                "Fat Mach-O: invalid slice alignment/range")
        child = parse_macho(data[offset:offset + size])
        child_machine, child_subtype = struct.unpack_from("<II", data, offset + 4)
        require((machine, subtype) == (child_machine, child_subtype), "Fat Mach-O: slice identity mismatch")
        arches.extend(child.architectures)
        slices.append((offset, offset + size))
    slices.sort()
    require(slices[0][1] <= slices[1][0] and set(arches) == {Architecture.ARM64, Architecture.X86_64},
            "Fat Mach-O: overlapping or duplicate/wrong slices")
    return ParsedTarget(Container.FAT, (Architecture.ARM64, Architecture.X86_64), ABI.MACOS, tuple(r.regions))


def elf_notes(r: Reader, offset: int, size: int) -> None:
    notes = Reader(r.data, "ELF notes", offset, offset + size)
    while notes.remaining:
        namesize, descsize, _ = notes.unpack("<III", notes.pos, "note header")
        notes.pos += 12
        notes.take((namesize + 3) & ~3, "note name/padding")
        notes.take((descsize + 3) & ~3, "note descriptor/padding")
    r.regions.extend(notes.regions)


def parse_elf(data: bytes) -> ParsedTarget:
    r = Reader(data, "ELF64")
    r.span(0, 64, "ELF64 header")
    require(data[:8] == b"\x7fELF\x02\x01\x01\x00", "ELF64: expected little-endian System V ELF64")
    kind, machine, version, entry, phoff, shoff, flags, ehsize, phsize, phcount, shsize, shcount, shnames = r.unpack(
        "<HHIQQQIHHHHHH", 16, "ELF64 fields")
    arch = architecture(machine, {183: Architecture.ARM64, 62: Architecture.X86_64, 243: Architecture.RISCV64}, "ELF64")
    require(kind == 2 and version == 1 and ehsize == 64 and phsize == 56 and 0 < phcount < 0xFFFF and phoff >= 64,
            "ELF64: invalid executable/program header layout")
    require(flags == (4 if arch == Architecture.RISCV64 else 0), "ELF64: unexpected architecture ABI flags")
    r.table(phoff, phcount, phsize, "program header table")
    entry_mapped = False
    for index in range(phcount):
        kind, permissions, offset, vaddr, _, filesz, memsz, align = r.unpack(
            "<II6Q", phoff + index * phsize, "program header")
        r.span(offset, filesz, "program data")
        require(filesz <= memsz and vaddr + memsz <= 1 << 64 and
                (align in (0, 1) or power_of_two(align) and offset % align == vaddr % align),
                "ELF64: invalid program sizes/alignment")
        require(kind not in (2, 3), "ELF64: expected static executable, not dynamic/interpreter image")
        if kind == 1 and permissions & 1 and vaddr <= entry < vaddr + filesz:
            entry_mapped = True
    require(entry_mapped, "ELF64: entry outside executable file-backed PT_LOAD")
    if shcount == 0:
        require(shoff == 0 and shnames == 0 and shsize in (0, 64), "ELF64: unsupported/inconsistent empty section table")
    else:
        require(shoff >= 64 and shsize == 64 and shcount < 0xFF00 and shnames < shcount,
                "ELF64: invalid section table layout")
        r.table(shoff, shcount, shsize, "section header table")
        sections = []
        for index in range(shcount):
            section = r.unpack("<II4QII2Q", shoff + index * 64, "section header")
            name, kind, _, address, offset, size, link, _, align, entsize = section
            require(address + size <= 1 << 64, "ELF64: section address overflow")
            require((align in (0, 1) or power_of_two(align)) and link < shcount and
                    (entsize == 0 or size % entsize == 0), "ELF64: invalid section alignment/link/entry size")
            if kind != 8:
                r.span(offset, size, "section data")
            if kind == 7:
                elf_notes(r, offset, size)
            sections.append(section)
        if shnames:
            strings = sections[shnames]
            require(strings[1] == 3, "ELF64: section names do not reference a string table")
            for section in sections:
                r.cstring(strings[4] + section[0], strings[4] + strings[5], "section name")
        for section in sections:
            if section[1] in (2, 11):
                require(section[9] == 24 and section[6] > 0 and sections[section[6]][1] == 3,
                        "ELF64: invalid symbol table/string link")
                strings = sections[section[6]]
                for off in range(section[4], section[4] + section[5], 24):
                    name, = r.unpack("<I", off, "symbol name offset")
                    r.cstring(strings[4] + name, strings[4] + strings[5], "symbol name")
    return ParsedTarget(Container.ELF, (arch,), ABI.ELF_SYSV, tuple(r.regions))


def parse_pe(data: bytes) -> ParsedTarget:
    r = Reader(data, "PE32+")
    r.span(0, 64, "DOS header")
    require(data[:2] == b"MZ", "PE32+: missing DOS signature")
    pe, = r.unpack("<I", 60, "PE header offset")
    require(pe >= 64 and pe % 4 == 0, "PE32+: invalid PE header offset")
    require(r.unpack("<4s", pe, "PE signature")[0] == b"PE\0\0", "PE32+: missing PE signature")
    machine, count, _, symoff, symcount, optsize, characteristics = r.unpack("<HHIIIHH", pe + 4, "COFF header")
    arch = architecture(machine, {0x8664: Architecture.X86_64, 0xAA64: Architecture.ARM64}, "PE32+")
    require(count > 0 and characteristics & 2 and not characteristics & 0x2000,
            "PE32+: expected executable, not DLL/empty section image")
    optional = pe + 24
    r.span(optional, optsize, "optional header")
    require(optsize >= 112 and r.unpack("<H", optional, "optional magic")[0] == 0x20B,
            "PE32+: invalid PE32+ optional header")
    entry, = r.unpack("<I", optional + 16, "entry RVA")
    section_align, file_align = r.unpack("<II", optional + 32, "alignment fields")
    image_size, headers_size = r.unpack("<II", optional + 56, "image/header sizes")
    subsystem, = r.unpack("<H", optional + 68, "subsystem")
    directories, = r.unpack("<I", optional + 108, "directory count")
    require(power_of_two(section_align) and power_of_two(file_align) and section_align >= file_align and
            image_size % section_align == 0 and headers_size % file_align == 0 and subsystem == 3,
            "PE32+: invalid console image size/alignment")
    require(directories <= (optsize - 112) // 8, "PE32+: directory table exceeds optional header")
    table = optional + optsize
    r.table(table, count, 40, "section table")
    require(headers_size >= table + count * 40, "PE32+: section table outside headers")
    r.span(0, headers_size, "file headers")
    sections = []
    entry_mapped = False
    physical = []
    virtual = []
    for index in range(count):
        name, vsize, vaddr, rawsize, rawoff, reloc, lines, nreloc, nlines, permissions = r.unpack(
            "<8s6I2HI", table + index * 40, "section header")
        require(vaddr % section_align == 0 and vaddr + max(vsize, rawsize) <= image_size,
                "PE32+: section outside image/alignment")
        if rawsize:
            require(rawoff >= headers_size and rawoff % file_align == 0 and rawsize % file_align == 0,
                    "PE32+: invalid raw section alignment")
            r.span(rawoff, rawsize, "raw section")
            physical.append((rawoff, rawoff + rawsize))
        if max(vsize, rawsize):
            virtual.append((vaddr, vaddr + max(vsize, rawsize)))
        if nreloc:
            r.table(reloc, nreloc, 10, "section relocation table")
        if nlines:
            r.table(lines, nlines, 6, "line number table")
        if permissions & 0x20000000 and vaddr <= entry < vaddr + min(vsize, rawsize):
            entry_mapped = True
        sections.append((vaddr, vsize, rawoff, rawsize))
    for spans in (physical, virtual):
        spans.sort()
        require(all(a[1] <= b[0] for a, b in zip(spans, spans[1:])), "PE32+: overlapping sections")
    require(entry_mapped, "PE32+: entry outside executable file-backed section")

    def mapped(rva: int, size: int, label: str) -> int:
        if 0 <= rva <= headers_size and size <= headers_size - rva:
            r.span(rva, size, label)
            return rva
        for address, vsize, fileoff, rawsize in sections:
            if address <= rva <= address + min(vsize, rawsize) and size <= address + min(vsize, rawsize) - rva:
                offset = fileoff + rva - address
                r.span(offset, size, label)
                return offset
        raise TargetFormatError(f"PE32+: {label} RVA is not file-backed")

    def string(rva: int, label: str) -> bytes:
        offset = mapped(rva, 1, label)
        for address, vsize, fileoff, rawsize in sections:
            if address <= rva < address + min(vsize, rawsize):
                return r.cstring(offset, fileoff + min(vsize, rawsize), label)
        return r.cstring(offset, headers_size, label)

    directory_values = []
    for index in range(directories):
        address, size = r.unpack("<II", optional + 112 + index * 8, "data directory")
        require((address == 0) == (size == 0), "PE32+: inconsistent directory RVA/size")
        if size:
            require(index in (1, 4, 12), f"PE32+: unsupported emitted data directory {index}")
            if index == 4:
                require(address % 8 == 0, "PE32+: unaligned certificate table")
                r.span(address, size, "certificate table")
                certificates = Reader(data, "PE certificates", address, address + size)
                while certificates.remaining:
                    length, _, _ = certificates.unpack("<IHH", certificates.pos, "certificate header")
                    require(length >= 8, "PE32+: invalid certificate length")
                    certificates.take((length + 7) & ~7, "certificate and alignment")
            else:
                mapped(address, size, "data directory")
        directory_values.append((address, size))
    require(directories > 12 and directory_values[1][0] and directory_values[12][0],
            "PE32+: missing Windows import/IAT directories")
    imports = []
    address, size = directory_values[1]
    require(size >= 40 and size % 20 == 0, "PE32+: invalid import descriptor table size")
    base = mapped(address, size, "import descriptors")
    terminated = False
    for index in range(size // 20):
        lookup, timestamp, chain, dll_rva, iat = r.unpack("<5I", base + index * 20, "import descriptor")
        if not any((lookup, timestamp, chain, dll_rva, iat)):
            terminated = True
            break
        require(dll_rva > 0 and iat > 0, "PE32+: incomplete import descriptor")
        dll = ascii_name(string(dll_rva, "DLL name"), "PE DLL")
        thunk_rva = lookup or iat
        # Bound the loop by file size; each iteration must map both complete entries.
        for slot in range(len(data) // 8 + 1):
            thunk, = r.unpack("<Q", mapped(thunk_rva + slot * 8, 8, "import lookup"), "import thunk")
            iat_value, = r.unpack("<Q", mapped(iat + slot * 8, 8, "import address table"), "IAT entry")
            require(iat_value == thunk, "PE32+: unbound lookup/IAT mismatch")
            if thunk == 0:
                break
            if thunk & (1 << 63):
                name = f"ordinal:{thunk & 0xFFFF}"
            else:
                require(thunk <= 0xFFFFFFFF, "PE32+: invalid hint/name RVA")
                mapped(thunk, 2, "import hint")
                name = ascii_name(string(thunk + 2, "import symbol"), "PE symbol")
            imports.append(Import(dll, name))
        else:
            raise TargetFormatError("PE32+: unterminated import thunk table")
    require(terminated and any(i.module.lower() == "kernel32.dll" and i.name == "ExitProcess" for i in imports),
            "PE32+: missing terminated kernel32 ExitProcess import")
    if symcount:
        require(symoff >= headers_size, "PE32+: symbol table overlaps file headers")
        r.table(symoff, symcount, 18, "COFF symbols")
        strings = symoff + symcount * 18
        length, = r.unpack("<I", strings, "COFF string table length")
        require(length >= 4, "PE32+: invalid COFF string table length")
        r.span(strings, length, "COFF string table")
    else:
        require(symoff == 0, "PE32+: unexpected empty symbol table pointer")
    return ParsedTarget(Container.PE, (arch,), ABI.WINDOWS, tuple(r.regions), tuple(imports))


_VALUE_TYPES = {0x7F, 0x7E, 0x7D, 0x7C, 0x7B, 0x70, 0x6F}


def value_type(r: Reader) -> int:
    value = r.byte()
    require(value in _VALUE_TYPES, "WASM: unsupported value type")
    return value


def limits(r: Reader, *, memory: bool) -> None:
    flags = r.uleb()
    require(flags in (0, 1), "WASM: unsupported limits flags")
    minimum = r.uleb()
    maximum = r.uleb() if flags else minimum
    require(minimum <= maximum and (not memory or maximum <= 65536), "WASM: invalid wasm32 limits")


def const_expr(r: Reader, *, globals_count: int, functions_count: int) -> None:
    opcode = r.byte()
    if opcode == 0x41:
        r.sleb(32)
    elif opcode == 0x42:
        r.sleb(64)
    elif opcode in (0x43, 0x44):
        r.take(4 if opcode == 0x43 else 8, "constant float")
    elif opcode == 0x23:
        require(r.uleb() < globals_count, "WASM: invalid const global index")
    elif opcode == 0xD0:
        require(r.byte() in (0x70, 0x6F), "WASM: invalid null reference type")
    elif opcode == 0xD2:
        require(r.uleb() < functions_count, "WASM: invalid function reference")
    else:
        raise TargetFormatError("WASM: unsupported constant expression")
    require(r.byte() == 0x0B, "WASM: unterminated constant expression")


def parse_wasm(data: bytes) -> ParsedTarget:
    r = Reader(data, "WASM")
    require(r.take(8, "WASM header") == b"\0asm\x01\0\0\0", "WASM: invalid version/header")
    types = []
    imported_type_ids = []
    imported_function_types = []
    function_types = []
    imports = []
    table_count = memory_count = global_count = code_count = data_segments = 0
    data_count = None
    exports = {}
    previous = 0
    seen = set()
    while r.remaining:
        section_id = r.byte()
        length = r.uleb()
        region = r.span(r.pos, length, f"WASM section {section_id}")
        section = Reader(data, f"WASM section {section_id}", region.offset, region.offset + length)
        r.pos += length
        require(section_id <= 12, "WASM: unsupported section id")
        if section_id == 0:
            section.name()
            section.pos = section.end  # Opaque custom payload is not import/type metadata.
            continue
        order = 9.5 if section_id == 12 else section_id
        require(section_id not in seen and order > previous, "WASM: duplicate/out-of-order section")
        previous = order
        seen.add(section_id)
        if section_id == 1:
            for _ in range(section.count(3)):
                require(section.byte() == 0x60, "WASM: expected function type")
                params = tuple(value_type(section) for _ in range(section.count()))
                results = tuple(value_type(section) for _ in range(section.count()))
                types.append((params, results))
        elif section_id == 2:
            for _ in range(section.count(4)):
                module, name, kind = section.name(), section.name(), section.byte()
                require(kind in (0, 1, 2, 3), "WASM: unsupported import kind")
                if kind == 0:
                    type_id = section.uleb()
                    require(type_id < len(types), "WASM: import type index out of bounds")
                    imported_type_ids.append(type_id)
                    imported_function_types.append((name, types[type_id]))
                elif kind == 1:
                    require(section.byte() in (0x70, 0x6F), "WASM: invalid imported table type")
                    limits(section, memory=False)
                    table_count += 1
                elif kind == 2:
                    limits(section, memory=True)
                    memory_count += 1
                else:
                    value_type(section)
                    require(section.byte() in (0, 1), "WASM: invalid imported global mutability")
                    global_count += 1
                imports.append(Import(module, name, ("function", "table", "memory", "global")[kind]))
        elif section_id == 3:
            for _ in range(section.count()):
                type_id = section.uleb()
                require(type_id < len(types), "WASM: function type index out of bounds")
                function_types.append(type_id)
        elif section_id == 4:
            for _ in range(section.count(2)):
                require(section.byte() in (0x70, 0x6F), "WASM: invalid table type")
                limits(section, memory=False)
                table_count += 1
        elif section_id == 5:
            for _ in range(section.count(2)):
                limits(section, memory=True)
                memory_count += 1
        elif section_id == 6:
            for _ in range(section.count(4)):
                value_type(section)
                require(section.byte() in (0, 1), "WASM: invalid global mutability")
                const_expr(section, globals_count=global_count, functions_count=len(imported_type_ids) + len(function_types))
                global_count += 1
        elif section_id == 7:
            for _ in range(section.count(3)):
                name, kind, index = section.name(), section.byte(), section.uleb()
                counts = (len(imported_type_ids) + len(function_types), table_count, memory_count, global_count)
                require(name not in exports and kind < 4 and index < counts[kind], "WASM: duplicate/invalid export index")
                exports[name] = (kind, index)
        elif section_id == 8:
            index = section.uleb()
            all_types = imported_type_ids + function_types
            require(index < len(all_types) and types[all_types[index]] == ((), ()), "WASM: invalid start function")
        elif section_id == 9:
            for _ in range(section.count()):
                flags = section.uleb()
                require(flags <= 7, "WASM: unsupported element segment flags")
                if flags in (0, 2, 4, 6):
                    table = section.uleb() if flags in (2, 6) else 0
                    require(table < table_count, "WASM: invalid element table index")
                    const_expr(section, globals_count=global_count, functions_count=len(imported_type_ids) + len(function_types))
                if flags in (1, 2, 3):
                    require(section.byte() == 0, "WASM: invalid element kind")
                elif flags in (5, 6, 7):
                    require(section.byte() in (0x70, 0x6F), "WASM: invalid element reference type")
                for _ in range(section.count()):
                    total_functions = len(imported_type_ids) + len(function_types)
                    if flags < 4:
                        require(section.uleb() < total_functions, "WASM: invalid element function index")
                    else:
                        const_expr(section, globals_count=global_count, functions_count=total_functions)
        elif section_id == 10:
            code_count = section.count(2)
            require(code_count == len(function_types), "WASM: code/function count mismatch")
            for _ in range(code_count):
                size = section.uleb()
                body_region = section.span(section.pos, size, "function body")
                body = Reader(data, "WASM code body", body_region.offset, body_region.offset + size)
                section.pos += size
                for _ in range(body.count(2)):
                    body.uleb()
                    value_type(body)
                require(body.remaining > 0 and data[body.end - 1] == 0x0B, "WASM: truncated/unterminated function body")
                r.regions.extend(body.regions)
        elif section_id == 11:
            data_segments = section.count(2)
            for _ in range(data_segments):
                flags = section.uleb()
                require(flags in (0, 1, 2), "WASM: unsupported data segment flags")
                if flags != 1:
                    memory = section.uleb() if flags == 2 else 0
                    require(memory < memory_count, "WASM: invalid data memory index")
                    const_expr(section, globals_count=global_count, functions_count=len(imported_type_ids) + len(function_types))
                section.take(section.uleb(), "data segment bytes")
        elif section_id == 12:
            data_count = section.uleb()
        require(section.pos == section.end, f"WASM: unconsumed/truncated section {section_id}")
        r.regions.extend(section.regions)
    require(types and function_types and code_count == len(function_types) and memory_count == 1 and
            exports.get("memory") == (2, 0), "WASM: missing compiler module functions/code/exported memory")
    require(data_count is None or data_count == data_segments, "WASM: data count/section mismatch")
    if imports:
        require(all(i.kind == "function" and i.module == "wasi_snapshot_preview1" for i in imports),
                "WASM: unsupported declared import ABI")
        require({"fd_write", "proc_exit"} <= {i.name for i in imports}, "WASI: missing required actual function imports")
        required_signatures = {"fd_write": ((0x7F,) * 4, (0x7F,)), "proc_exit": ((0x7F,), ())}
        for name, signature in imported_function_types:
            if name in required_signatures:
                require(signature == required_signatures[name], f"WASI: incorrect {name} import signature")
        require("_start" in exports and exports["_start"][0] == 0, "WASI: missing _start function export")
        all_types = imported_type_ids + function_types
        require(types[all_types[exports["_start"][1]]] == ((), ()), "WASI: invalid _start signature")
        abi = ABI.WASI
    else:
        abi = ABI.BARE_WASM
    return ParsedTarget(Container.WASM, (Architecture.WASM32,), abi, tuple(r.regions), tuple(imports))


def parse_target(data: bytes, expected: ExpectedTarget) -> ParsedTarget:
    magic = data[:4]
    if magic == b"\xcf\xfa\xed\xfe":
        parsed = parse_macho(data)
    elif magic == b"\xca\xfe\xba\xbe":
        parsed = parse_fat(data)
    elif magic == b"\x7fELF":
        parsed = parse_elf(data)
    elif data[:2] == b"MZ":
        parsed = parse_pe(data)
    elif magic == b"\0asm":
        parsed = parse_wasm(data)
    else:
        raise TargetFormatError("unknown/truncated container header")
    require((parsed.container, parsed.architectures, parsed.abi) ==
            (expected.container, expected.architectures, expected.abi), f"wrong container/architecture/import ABI for {expected.filename}")
    return parsed
