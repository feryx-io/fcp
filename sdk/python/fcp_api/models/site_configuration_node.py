from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SiteConfigurationNode")



@_attrs_define
class SiteConfigurationNode:
    """ One of a site's nodes on its settings store.

        Attributes:
            node_id (str):
            kind (str):
            version (int): The store version it applied.
            source (str): `admin`, `last_known_good` or `bootstrap_only`.
            pending_restart (list[str] | Unset): Restart-only keys changed since it started.
            drift (list[str] | Unset): Keys its file still sets that the store holds: not applied.
            restarting (bool | Unset):
            error (None | str | Unset):
     """

    node_id: str
    kind: str
    version: int
    source: str
    pending_restart: list[str] | Unset = UNSET
    drift: list[str] | Unset = UNSET
    restarting: bool | Unset = UNSET
    error: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        node_id = self.node_id

        kind = self.kind

        version = self.version

        source = self.source

        pending_restart: list[str] | Unset = UNSET
        if not isinstance(self.pending_restart, Unset):
            pending_restart = self.pending_restart



        drift: list[str] | Unset = UNSET
        if not isinstance(self.drift, Unset):
            drift = self.drift



        restarting = self.restarting

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "node_id": node_id,
            "kind": kind,
            "version": version,
            "source": source,
        })
        if pending_restart is not UNSET:
            field_dict["pending_restart"] = pending_restart
        if drift is not UNSET:
            field_dict["drift"] = drift
        if restarting is not UNSET:
            field_dict["restarting"] = restarting
        if error is not UNSET:
            field_dict["error"] = error

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        node_id = d.pop("node_id")

        kind = d.pop("kind")

        version = d.pop("version")

        source = d.pop("source")

        pending_restart = cast(list[str], d.pop("pending_restart", UNSET))


        drift = cast(list[str], d.pop("drift", UNSET))


        restarting = d.pop("restarting", UNSET)

        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        site_configuration_node = cls(
            node_id=node_id,
            kind=kind,
            version=version,
            source=source,
            pending_restart=pending_restart,
            drift=drift,
            restarting=restarting,
            error=error,
        )


        site_configuration_node.additional_properties = d
        return site_configuration_node

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
