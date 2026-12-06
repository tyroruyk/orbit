import type { IndexedFile, IndexedFolder } from "./database";

export type FolderTreeNode = {
  name: string;
  path: string;
  directories: FolderTreeNode[];
  files: IndexedFile[];
  fileCount: number;
};

function normalizePath(path: string): string {
  const normalized = path.replace(/\\/g, "/");
  const trimmed = normalized.replace(/\/+$/, "");

  if (!trimmed) {
    return "/";
  }

  return /^[A-Za-z]:$/.test(trimmed) ? `${trimmed}/` : trimmed;
}

function relativePath(filePath: string, folderPath: string): string | null {
  if (filePath === folderPath) {
    return "";
  }

  const prefix = folderPath.endsWith("/") ? folderPath : `${folderPath}/`;
  return filePath.startsWith(prefix) ? filePath.slice(prefix.length) : null;
}

function createDirectory(name: string, path: string): FolderTreeNode {
  return { name, path, directories: [], files: [], fileCount: 0 };
}

export function buildFolderTree(
  folders: IndexedFolder[],
  files: IndexedFile[]
): FolderTreeNode[] {
  const roots = folders.map((folder) =>
    createDirectory(folder.path, folder.path)
  );
  const normalizedRoots = folders.map((folder) => normalizePath(folder.path));

  for (const file of files) {
    const normalizedFilePath = normalizePath(file.path);
    let ownerIndex = -1;
    let ownerRelativePath = "";
    let ownerPathLength = -1;

    for (let index = 0; index < normalizedRoots.length; index += 1) {
      const candidate = relativePath(normalizedFilePath, normalizedRoots[index]);

      if (candidate !== null && normalizedRoots[index].length > ownerPathLength) {
        ownerIndex = index;
        ownerRelativePath = candidate;
        ownerPathLength = normalizedRoots[index].length;
      }
    }

    if (ownerIndex === -1 || !ownerRelativePath) {
      continue;
    }

    const parts = ownerRelativePath.split("/");
    const fileName = parts.pop();
    if (!fileName) {
      continue;
    }

    let parent = roots[ownerIndex];
    let currentPath = folders[ownerIndex].path.replace(/[\\/]+$/, "");

    for (const part of parts) {
      currentPath = `${currentPath}/${part}`;
      let directory = parent.directories.find((child) => child.name === part);

      if (!directory) {
        directory = createDirectory(part, currentPath);
        parent.directories.push(directory);
      }

      parent = directory;
    }

    parent.files.push(file);
  }

  function finalize(node: FolderTreeNode): number {
    node.directories.sort((left, right) =>
      left.name.localeCompare(right.name, undefined, { sensitivity: "base" })
    );
    node.files.sort((left, right) =>
      left.name.localeCompare(right.name, undefined, { sensitivity: "base" })
    );
    node.fileCount =
      node.files.length +
      node.directories.reduce((count, directory) => count + finalize(directory), 0);
    return node.fileCount;
  }

  roots.forEach(finalize);
  return roots;
}
