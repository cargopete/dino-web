#!/usr/bin/env python3
"""Writes a PDF of a .docx with its table of contents filled in: argv[1] the
.docx, argv[2] the PDF, argv[3] a scratch directory for LibreOffice's profile.

`soffice --convert-to` exports a TOC field as the text it was saved with, so
this drives LibreOffice over UNO to update every index first. It needs the
system Python, where python3-uno lives, not the venv's.
"""

import os
import subprocess
import sys
import time

import uno
from com.sun.star.beans import PropertyValue
from com.sun.star.connection import NoConnectException


def prop(name, value):
    p = PropertyValue()
    p.Name, p.Value = name, value
    return p


def main(source, dest, work):
    pipe = f"dancho{os.getpid()}"
    office = subprocess.Popen(
        [
            sys.argv[4] if len(sys.argv) > 4 else "soffice",
            "-env:UserInstallation=" + uno.systemPathToFileUrl(os.path.join(work, "profile")),
            "--headless",
            "--norestore",
            "--nologo",
            f"--accept=pipe,name={pipe};urp;",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        resolver = uno.getComponentContext().ServiceManager.createInstanceWithContext(
            "com.sun.star.bridge.UnoUrlResolver", uno.getComponentContext()
        )
        # A fresh profile takes a few seconds to set up before the pipe answers.
        for _ in range(60):
            try:
                ctx = resolver.resolve(f"uno:pipe,name={pipe};urp;StarOffice.ComponentContext")
                break
            except NoConnectException:
                if office.poll() is not None:
                    sys.exit("LibreOffice exited before it answered")
                time.sleep(0.5)
        else:
            sys.exit("LibreOffice did not answer")
        desktop = ctx.ServiceManager.createInstanceWithContext("com.sun.star.frame.Desktop", ctx)
        doc = desktop.loadComponentFromURL(
            uno.systemPathToFileUrl(os.path.abspath(source)), "_blank", 0, (prop("Hidden", True),)
        )
        if doc is None:
            sys.exit("LibreOffice could not open the document")
        indexes = doc.getDocumentIndexes()
        # Twice: the first fill can push the headings onto later pages.
        for _ in range(2):
            for i in range(indexes.getCount()):
                indexes.getByIndex(i).update()
        doc.storeToURL(
            uno.systemPathToFileUrl(os.path.abspath(dest)), (prop("FilterName", "writer_pdf_Export"),)
        )
        doc.close(True)
        try:
            desktop.terminate()
        except Exception:  # The bridge drops as it quits.
            pass
    finally:
        try:
            office.wait(timeout=10)
        except subprocess.TimeoutExpired:
            office.kill()


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3])
