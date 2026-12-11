from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.platform_webhook_request import PlatformWebhookRequest
from ...models.platform_webhook_response import PlatformWebhookResponse
from typing import cast



def _get_kwargs(
    id: str,
    *,
    body: PlatformWebhookRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/webhooks/{id}".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PlatformWebhookResponse:
    if response.status_code == 200:
        response_200 = PlatformWebhookResponse.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PlatformWebhookResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: PlatformWebhookRequest,

) -> Response[ErrorResponse | PlatformWebhookResponse]:
    """ PUT /api/v1/system/webhooks/{id} — replaces it whole, but for a secret
    left out.

    Args:
        id (str):
        body (PlatformWebhookRequest): A platform webhook, whole: a `PUT` replaces it, but for its
            secret.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PlatformWebhookResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: PlatformWebhookRequest,

) -> ErrorResponse | PlatformWebhookResponse | None:
    """ PUT /api/v1/system/webhooks/{id} — replaces it whole, but for a secret
    left out.

    Args:
        id (str):
        body (PlatformWebhookRequest): A platform webhook, whole: a `PUT` replaces it, but for its
            secret.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PlatformWebhookResponse
     """


    return sync_detailed(
        id=id,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: PlatformWebhookRequest,

) -> Response[ErrorResponse | PlatformWebhookResponse]:
    """ PUT /api/v1/system/webhooks/{id} — replaces it whole, but for a secret
    left out.

    Args:
        id (str):
        body (PlatformWebhookRequest): A platform webhook, whole: a `PUT` replaces it, but for its
            secret.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PlatformWebhookResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: PlatformWebhookRequest,

) -> ErrorResponse | PlatformWebhookResponse | None:
    """ PUT /api/v1/system/webhooks/{id} — replaces it whole, but for a secret
    left out.

    Args:
        id (str):
        body (PlatformWebhookRequest): A platform webhook, whole: a `PUT` replaces it, but for its
            secret.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PlatformWebhookResponse
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
